//! `.md` dosyasını okuma/yazma: kodlama ve satır sonu korunur, yazma geçici adla yer değiştirir.
use super::markdown::read_markdown;
use crate::produce::{create_temp_file, io_err, rename_err};
use crate::CoreError;
use std::io::Write;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdEncoding {
    Utf8,
    Utf8Bom,
    Win1254,
    Utf16Le,
    Utf16Be,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
}

#[derive(Clone, Debug)]
pub struct MdText {
    /// Satır sonları `\n`'e indirgenmiş.
    pub text: String,
    pub encoding: MdEncoding,
    pub line_ending: LineEnding,
}

pub fn read_md_text(path: &Path) -> Result<MdText, CoreError> {
    let src = read_markdown(path)?;
    let crlf = src.text.matches("\r\n").count();
    let lf = src.text.matches('\n').count() - crlf;
    // Eşitlikte LF seçilir (yalnız CRLF çoğunluktaysa CRLF).
    let line_ending = if crlf > lf { LineEnding::Crlf } else { LineEnding::Lf };
    let text = if crlf > 0 { src.text.replace("\r\n", "\n") } else { src.text };
    Ok(MdText { text, encoding: src.encoding, line_ending })
}

/// Her zaman UTF-8; geçici dosya yazılıp yerini alır (kullanıcının `x.md.tmp` gibi dosyalarına dokunulmaz).
pub fn write_md_text(path: &Path, text: &str, line_ending: LineEnding, bom: bool) -> Result<(), CoreError> {
    write_md_text_guarded(path, text, line_ending, bom, || Ok(()))
}

/// `before_replace` geçici dosya yazılıp `sync_all` yapıldıktan sonra, yer değiştirmeden önce çağrılır; `Err` ise hedefe dokunulmaz ve geçici dosya silinir.
pub fn write_md_text_guarded(path: &Path, text: &str, line_ending: LineEnding, bom: bool, before_replace: impl FnOnce() -> Result<(), CoreError>) -> Result<(), CoreError> {
    let (mut tmp, mut file) = create_temp_file(path)?;
    let mut bytes = Vec::with_capacity(text.len() + 3);
    if bom {
        bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
    }
    match line_ending {
        LineEnding::Lf => bytes.extend_from_slice(text.as_bytes()),
        LineEnding::Crlf => bytes.extend_from_slice(text.replace('\n', "\r\n").as_bytes()),
    }
    file.write_all(&bytes).and_then(|()| file.sync_all()).map_err(|e| io_err(&e))?;
    drop(file);
    before_replace()?;
    // Windows'ta `rename` var olan hedefin yerini alır (MoveFileExW + REPLACE_EXISTING).
    std::fs::rename(&tmp.path, path).map_err(|e| rename_err(&e, path))?;
    tmp.disarm();
    Ok(())
}
