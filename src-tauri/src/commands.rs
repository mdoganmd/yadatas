use crate::dto::{DocInfoDto, ErrorDto, FontDto, PageLinkDto, PropertiesDto, RecentDto, SearchHitDto, StartupDto};
use crate::ocr_cmds::{read_config, Readers};
use crate::pending::PendingPaths;
use crate::perf::Perf;
use crate::prefetch::Prefetch;
use crate::recovery::Recovery;
use crate::sessions::{OpenError, Sessions};
use crate::store::{Resume, Settings, SettingsPatch, Store};
use crate::windows::Windows;
use pdf_core::DocWorker;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State, Window};

/// Açma akışı (komut ve başlangıç ön açması ortak): damga, tekilleştirmeli açma, geçmişe işleme.
/// Damga okunamazsa geçmişe dokunulmaz ve `resume` None olur.
pub fn open_with_history(
    sessions: &Sessions,
    store: &Store,
    path: PathBuf,
    password: Option<String>,
    owner: &str,
    alive: impl Fn(&str) -> bool,
) -> Result<(u32, Arc<DocWorker>, Option<Resume>), OpenError> {
    let (id, worker, st) = sessions.open(path, password, owner, alive)?;
    let resume = st.and_then(|st| sessions.file(id).and_then(|(abs, _)| store.opened(&abs, st)));
    Ok((id, worker, resume))
}

/// `render_page` ve `render_ref` ortak ikili biçimi: genişlik, yükseklik, bayraklar (u32 LE) ve RGBA.
pub fn page_response(page: &pdf_core::RenderedPage) -> Response {
    let mut out = Vec::with_capacity(12 + page.rgba.len());
    out.extend_from_slice(&page.width.to_le_bytes());
    out.extend_from_slice(&page.height.to_le_bytes());
    out.extend_from_slice(&(u32::from(page.downscaled) | u32::from(page.font_substituted) << 1).to_le_bytes());
    out.extend_from_slice(&page.rgba);
    Response::new(out)
}

// Async komutlar UI iş parçacığında değil, async çalışma zamanında koşar.
#[tauri::command]
pub async fn open_document(app: AppHandle, window: Window, path: String, password: Option<String>) -> Result<DocInfoDto, ErrorDto> {
    tauri::async_runtime::spawn_blocking(move || {
        let t = Instant::now();
        let path = PathBuf::from(path);
        let (id, worker, resume) = open_with_history(
            &app.state::<Sessions>(), &app.state::<Store>(), path, password,
            window.label(), |label| app.state::<Windows>().is_open(label),
        ).map_err(|failure| {
            if let Some((owner, doc_id)) = failure.other {
                crate::windows::bring_to_front(&app, &owner);
                let _ = app.emit_to(&owner, "select-path", serde_json::json!({ "docId": doc_id }));
            }
            failure.error
        })?;
        main_only(window.label(), || app.state::<Perf>().opened(t.elapsed().as_secs_f64() * 1000.0));
        Ok(crate::udf_tab::doc_dto(&app.state::<Sessions>(), id, &worker, &worker.info(), resume))
    })
    .await
    .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })?
}

#[tauri::command]
pub async fn render_page(
    app: AppHandle,
    doc_id: u32,
    index: u32,
    scale: f32,
    generation: u64,
    screen: Option<bool>,
    thumbnail: Option<bool>,
) -> Result<Response, ErrorDto> {
    // `screen`: sayfa görünümü; not simgeleri çizilmez (küçük resim ve yazdırma önizlemesi çizer).
    let screen = screen.unwrap_or(false);
    let prefetch = app.state::<Prefetch>();
    // Başlangıç belgesinin ilk istekleri önceden çizilmiş olabilir; nesil bu istekler için önemsizdir.
    let page = match screen.then(|| prefetch.take_page(doc_id, index, scale)).flatten() {
        Some(p) => p,
        None => {
            let worker = app.state::<Sessions>().get(doc_id)?;
            tauri::async_runtime::spawn_blocking(move || {
                if screen {
                    worker.render_screen(index, scale, generation)
                } else if thumbnail.unwrap_or(false) {
                    worker.render_thumbnail(index, scale, generation)
                } else {
                    worker.render(index, scale, generation)
                }
            })
                .await
                .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })??
        }
    };
    Ok(page_response(&page))
}

/// Arama kutusunun `maxLength` sınırıyla aynı olmalı.
const MAX_QUERY_CHARS: usize = 256;

#[tauri::command]
pub async fn search_pages(
    sessions: State<'_, Sessions>,
    doc_id: u32,
    query: String,
    from: u32,
    to: u32,
    max_hits: u32,
    include_ocr: Option<bool>,
) -> Result<Vec<SearchHitDto>, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    if query.chars().count() > MAX_QUERY_CHARS {
        return Ok(Vec::new());
    }
    let hits = tauri::async_runtime::spawn_blocking(move || worker.search_with(&query, from, to, max_hits as usize, include_ocr.unwrap_or(false)))
        .await
        .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })??;
    Ok(hits.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn page_links(sessions: State<'_, Sessions>, doc_id: u32, index: u32) -> Result<Vec<PageLinkDto>, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    let links = tauri::async_runtime::spawn_blocking(move || worker.links(index))
        .await
        .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })??;
    Ok(links.into_iter().map(Into::into).collect())
}

/// `shown`: UDF sekmesinde `.udf` kaynağı (işçinin geçici PDF'i değil).
pub fn properties_of(worker: &DocWorker, shown: Option<PathBuf>) -> Result<PropertiesDto, ErrorDto> {
    Ok(PropertiesDto::new(worker.properties()?, &shown.unwrap_or_else(|| worker.path()), worker.info().signed))
}

#[tauri::command]
pub async fn document_properties(sessions: State<'_, Sessions>, doc_id: u32) -> Result<PropertiesDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    let shown = sessions.udf(doc_id).map(|u| u.source);
    let props = tauri::async_runtime::spawn_blocking(move || properties_of(&worker, shown))
        .await
        .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })??;
    Ok(props)
}

#[tauri::command]
pub async fn document_fonts(sessions: State<'_, Sessions>, doc_id: u32) -> Result<Vec<FontDto>, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    let fonts = tauri::async_runtime::spawn_blocking(move || worker.fonts())
        .await
        .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })??;
    Ok(fonts.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub fn set_generation(sessions: State<'_, Sessions>, doc_id: u32, generation: u64) -> Result<(), ErrorDto> {
    sessions.get(doc_id)?.set_generation(generation);
    Ok(())
}

#[tauri::command]
pub fn close_document(window: Window, sessions: State<'_, Sessions>, recovery: State<'_, Recovery>, doc_id: u32) -> Result<(), ErrorDto> {
    if sessions.owner(doc_id).as_deref() == Some(window.label()) {
        close_document_inner(&sessions, &recovery, doc_id)?;
    }
    Ok(())
}

pub(crate) fn close_document_inner(sessions: &Sessions, recovery: &Recovery, doc_id: u32) -> Result<(), ErrorDto> {
    recovery.close(sessions, doc_id);
    Ok(())
}

pub(crate) fn main_only<T: Default>(label: &str, action: impl FnOnce() -> T) -> T {
    if label == "main" { action() } else { T::default() }
}

#[tauri::command]
pub async fn take_startup_document(app: AppHandle, window: Window) -> Result<Option<StartupDto>, ErrorDto> {
    // Önceden açma sürüyorsa bekler; async çalışma zamanını tıkamamak için ayrı iş parçacığında.
    tauri::async_runtime::spawn_blocking(move || main_only(window.label(), || app.state::<Prefetch>().take_document()))
        .await
        .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })
}

#[tauri::command]
pub fn take_pending_paths(window: tauri::Window, pending: State<'_, PendingPaths>, windows: State<'_, Windows>) -> Vec<String> {
    windows.take_paths(window.label(), &pending)
}

#[tauri::command]
pub fn report_first_paint(app: AppHandle, window: Window, perf: State<'_, Perf>) {
    if let Some(code) = main_only(window.label(), || perf.first_paint()) {
        app.exit(code);
    }
}

#[tauri::command]
pub fn get_settings(store: State<'_, Store>) -> Settings {
    store.settings()
}

#[tauri::command]
pub fn update_settings(window: Window, store: State<'_, Store>, recovery: State<'_, Recovery>, readers: State<'_, Readers>, patch: SettingsPatch) -> Result<Settings, ErrorDto> {
    let app = window.app_handle();
    let consented = patch.update_consent == Some(true);
    let result = recovery.set_settings(&store, patch, |merged| {
        readers.configure(read_config(merged));
        let windows = app.webview_windows();
        emit_settings(windows.keys().map(String::as_str), window.label(), merged, |label, settings| {
            let _ = app.emit_to(label, "settings-changed", settings);
        });
    });
    // İzin yazıldıysa (kurtarma temizliği hata verse de) zamanı gelen denetim hemen yapılır.
    if consented {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { crate::update::auto_check(&app).await });
    }
    result
}

fn emit_settings<'a>(
    labels: impl IntoIterator<Item = &'a str>,
    sender: &str,
    merged: &Settings,
    mut emit: impl FnMut(&'a str, &Settings),
) {
    for label in labels {
        if label != sender {
            emit(label, merged);
        }
    }
}

/// Ayar kapalıysa ya da adres izinli değilse false; true ise adres işletim sistemine verilir.
pub fn external_action(settings: &Settings, url: &str) -> bool {
    settings.open_links && pdf_core::is_allowed_external(url)
}

/// Savunma katmanı: arayüz neyi yollarsa yollasın ayar ve izin listesi burada yeniden denetlenir.
/// Eklentinin serbest işlevi kullanılır; eklenti kaydedilmez, arayüz ona doğrudan erişemez.
#[tauri::command]
pub fn open_external(store: State<'_, Store>, url: String) -> Result<(), ErrorDto> {
    if !external_action(&store.settings(), &url) {
        return Ok(());
    }
    tauri_plugin_opener::open_url(&url, None::<&str>).map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })
}

/// Adres ve dosya adı burada sabittir: arayüz yol ya da adres veremez. "Dış bağlantıları tarayıcıda aç" yalnız belge içi bağlantılar içindir.
#[tauri::command]
pub fn open_source_code() -> Result<(), ErrorDto> {
    tauri_plugin_opener::open_url("https://github.com/mdoganmd/yadatas", None::<&str>).map_err(|_| ErrorDto::code("internal"))
}

#[tauri::command]
pub fn open_license() -> Result<(), ErrorDto> {
    // resource_dir değil: \\?\ önekli yol döndürebiliyor, kabuk onu açamaz. Windows'ta kaynaklar programın yanındadır.
    let exe = std::env::current_exe().map_err(|_| ErrorDto::code("internal"))?;
    tauri_plugin_opener::open_path(exe.with_file_name("LICENSE.txt"), None::<&str>).map_err(|_| ErrorDto::code("internal"))
}

#[tauri::command]
pub fn list_recent(store: State<'_, Store>) -> Vec<RecentDto> {
    store
        .recent(5)
        .into_iter()
        .map(|e| RecentDto {
            file_name: e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            folder: e.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            path: e.path.to_string_lossy().into_owned(),
            page: e.page,
        })
        .collect()
}

#[tauri::command]
pub fn clear_history(store: State<'_, Store>) -> Result<(), ErrorDto> {
    store.clear_history().map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })
}

#[tauri::command]
pub fn update_position(
    sessions: State<'_, Sessions>,
    store: State<'_, Store>,
    doc_id: u32,
    page: u32,
    zoom: f32,
    offset_frac: f32,
    book: bool,
) -> Result<(), ErrorDto> {
    let (path, stamp) = sessions.file(doc_id).ok_or(ErrorDto { code: "unknown_document", page: None, draft: None, reason: None })?;
    store.update_position(&path, stamp, page, zoom, offset_frac, book).map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_and_recovery_list_main_only() {
        assert_eq!(main_only("main", || Some(7)), Some(7));
        assert_eq!(main_only("w2", || -> Option<u32> { panic!("startup") }), None);
        assert_eq!(main_only("main", || vec![7]), vec![7]);
        assert!(main_only("w2", || -> Vec<u32> { panic!("recovery") }).is_empty());
    }

    #[test]
    fn settings_event_skips_sender() {
        let merged = Settings { auto_recovery: true, ..Settings::default() };
        let mut emitted = Vec::new();
        emit_settings(["main", "w2", "w3"], "w2", &merged, |label, settings| {
            emitted.push((label.to_owned(), settings.clone()));
        });
        assert_eq!(emitted, [("main".into(), merged.clone()), ("w3".into(), merged)]);
    }

    #[test]
    fn properties_dto_has_folder_and_signed() {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let sessions = Sessions::new();
        let (id, _, _) = sessions.open(fixtures.join("signed.pdf"), None, "main", |_| true).unwrap();
        let dto = properties_of(&sessions.get(id).unwrap(), None).unwrap();
        assert!(dto.signed);
        assert_eq!(dto.file_name, "signed.pdf");
        assert!(dto.folder.ends_with("fixtures"), "{}", dto.folder);
        assert!(dto.file_size.is_some());
    }

    #[test]
    fn external_action_respects_setting_and_allow_list() {
        let on = Settings::default();
        let off = Settings { open_links: false, ..Settings::default() };
        assert!(external_action(&on, "https://example.com/"));
        assert!(external_action(&on, "mailto:a@b.c"));
        assert!(!external_action(&off, "https://example.com/"));
        for bad in ["file:///C:/Windows/System32/calc.exe", "javascript:x", "calc.exe", "https://a b"] {
            assert!(!external_action(&on, bad), "{bad}");
        }
    }
}
