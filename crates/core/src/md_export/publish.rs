//! `.md` ve resim klasörünün yayımlanması: klasör adı `.md` adıyla aynı numarayı taşır, ikisi birlikte boş olmalıdır.
use super::{to_markdown, MdOptions, PageModel};
use crate::convert::rename_new;
use crate::names::conversion_paths;
use crate::produce::{create_temp_file, io_err};
use crate::CoreError;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

#[cfg(test)]
thread_local! {
    /// Yalnız testlerde: resim klasörü son adına taşındıktan sonra, `.md` taşınmadan önce aday `.md` yoluyla çağrılır.
    pub(crate) static BETWEEN: std::cell::RefCell<Option<Box<dyn Fn(&Path)>>> = const { std::cell::RefCell::new(None) };
}

/// Resimlerin yayımlanana kadar durduğu özel klasör: kısa, sabit uzunlukta ad (kaynak adından bağımsız), `create_dir` ile bu iş yaratır.
/// Düşünce yalnız bu işin yarattığı klasör silinir; yayımlanınca `disarm` edilir.
pub(crate) struct Staging {
    path: PathBuf,
    armed: bool,
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

impl Staging {
    pub(crate) fn create(folder: &Path) -> Result<Self, CoreError> {
        for _ in 0..64 {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u32);
            let n = nanos ^ std::process::id().rotate_left(16) ^ COUNTER.fetch_add(1, Relaxed).wrapping_mul(2_654_435_761);
            let path = folder.join(format!(".yd-{n:08x}.tmp"));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path, armed: true }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io_err(&e)),
            }
        }
        Err(CoreError::Internal("could not create staging folder".into()))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

enum Placed {
    Done,
    /// Ad bu arada başkasınca alındı; sonraki numara denenir.
    Taken,
}

fn taken(error: &io::Error, path: &Path) -> bool {
    error.kind() == io::ErrorKind::AlreadyExists || (error.kind() == io::ErrorKind::PermissionDenied && path.symlink_metadata().is_ok())
}

/// `images`: tam dolu özel resim klasörü (resim yoksa `None`; o zaman yalnız `.md` adı boş olmalıdır).
/// Sıra: özel klasör son adına yerine koymayan bir taşımayla yerleşir (ad doluysa sonraki numara), sonra `.md` `rename_new` ile.
/// `.md` adı alınmışsa ya da iptal/hata varsa klasör özel adına geri taşınır (resimler silinmez); silmek çağıranın `Staging`ine kalır.
pub(crate) fn publish_markdown(
    pages: &[PageModel],
    strip_headers: bool,
    images: Option<&Path>,
    folder: &Path,
    stem: &str,
    english_names: bool,
    cancel: &AtomicBool,
) -> Result<PathBuf, CoreError> {
    let suffix = if english_names { "_images" } else { "_gorseller" };
    for md_path in conversion_paths(folder, stem, "", ".md") {
        if cancel.load(Relaxed) {
            return Err(CoreError::Cancelled);
        }
        if md_path.symlink_metadata().is_ok() {
            continue;
        }
        let dir_name = format!("{}{suffix}", md_path.file_stem().unwrap_or_default().to_string_lossy());
        let dir_path = folder.join(&dir_name);
        if let Some(staging) = images {
            match rename_new(staging, &dir_path, Some(cancel)) {
                Ok(_) => {}
                Err(e) if taken(&e, &dir_path) => continue,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(CoreError::Cancelled),
                Err(e) => return Err(io_err(&e)),
            }
        }
        let placed = place(pages, strip_headers, images.map(|_| dir_name.as_str()), &md_path, cancel);
        if !matches!(placed, Ok(Placed::Done)) {
            if let Some(staging) = images {
                // Geri taşıma başarısız olursa klasör olduğu yerde kalır; hiçbir şey silinmez.
                let _ = rename_new(&dir_path, staging, None);
            }
        }
        match placed? {
            Placed::Done => return Ok(md_path),
            Placed::Taken => continue,
        }
    }
    unreachable!("u32 range is not exhausted")
}

fn place(pages: &[PageModel], strip_headers: bool, images_dir: Option<&str>, md_path: &Path, cancel: &AtomicBool) -> Result<Placed, CoreError> {
    #[cfg(test)]
    BETWEEN.with(|hook| hook.borrow().as_ref().map(|hook| hook(md_path)));
    if cancel.load(Relaxed) {
        return Err(CoreError::Cancelled);
    }
    let text = to_markdown(pages, &MdOptions { strip_headers, images_dir: images_dir.unwrap_or_default().to_owned() });
    let (mut tmp, mut file) = create_temp_file(md_path)?;
    file.write_all(text.as_bytes()).map_err(|e| io_err(&e))?;
    drop(file);
    match rename_new(&tmp.path, md_path, Some(cancel)) {
        Ok(moved) => {
            if moved {
                tmp.disarm();
            }
            Ok(Placed::Done)
        }
        Err(e) if taken(&e, md_path) => Ok(Placed::Taken),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(CoreError::Cancelled),
        Err(e) => Err(io_err(&e)),
    }
}
