mod args;
mod backdrop;
mod commands;
mod convert_cmds;
mod dto;
mod edit_cmds;
mod form_cmds;
mod marks_cmds;
mod md_recovery;
mod md_tab;
mod ocr_cmds;
pub mod office;
mod page_info_cmds;
mod redact_cmds;
mod scan_cmds;
mod pending;
mod print;
mod perf;
mod prefetch;
mod legacy_dir;
mod recovery;
mod sessions;
mod store;
mod udf_tab;
mod update;
mod window_state;
mod windows;
#[cfg(test)]
mod testtmp;

pub use perf::mark_start;

/// `--office-helper` kipi: Tauri başlatılmadan Office yardımcısı olarak çalışır.
pub fn office_helper_main() -> i32 {
    office::helper::run(std::io::stdin().lock(), std::io::stdout())
}
use tauri::webview::PageLoadEvent;
use tauri::{Manager, RunEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let args = args::parse_args(std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect());
    pdf_core::install_font_loader();
    let startup_file = args.file;
    let data_dir = args.data_dir;
    #[cfg(debug_assertions)]
    let update_source = update::Source::debug(args.update_test.as_deref());
    #[cfg(not(debug_assertions))]
    let update_source = update::Source::Release;
    tauri::Builder::default()
        // Tek kopya eklentisi, belgesine göre ilk eklenti olmalıdır.
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Some(f) = args::parse_args(argv).file {
                    let path = args::resolve_against(std::path::Path::new(&cwd), f);
                    windows::open_path(&app, path.to_string_lossy().into_owned());
                } else {
                    let source = app.state::<windows::Windows>().file_target();
                    if windows::open_new_window(app.clone(), source.clone()).await.is_err() {
                        if let Some(label) = source {
                            windows::notify_open_failed(&app, &label);
                        }
                    }
                }
            });
        }))
        .plugin(tauri_plugin_dialog::init())
        // Arayüze izni verilmez; yalnız update.rs kullanır.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(pending::PendingPaths::new())
        .manage(windows::Windows::default())
        .manage(sessions::Sessions::new())
        .manage(ocr_cmds::Readers::default())
        .manage(perf::Perf::new(args.perf_log))
        .manage(prefetch::Prefetch::new())
        .manage(print::PrintState::default())
        .manage(convert_cmds::ConvertState::default())
        .manage(scan_cmds::ScanState::default())
        .setup(move |app| {
            let dir = match data_dir {
                Some(d) => d,
                None => {
                    let d = app.path().app_data_dir()?;
                    // Kimlik değişti: eski ayarlar, klasörü okuyan her şeyden önce bir kez kopyalanır.
                    if let Err(e) = legacy_dir::migrate_legacy(&d) {
                        eprintln!("eski ayar klasörü taşınamadı: {:?}", e.kind());
                    }
                    d
                }
            };
            // Store ilk kez yazmadan önce bakılır: dosya varsa bu ilk kurulum değildir.
            let had_data = ["settings.json", "window-state.json", "history.json"].iter().any(|f| dir.join(f).exists());
            app.manage(recovery::Recovery::new(&dir));
            // Süpürme eşzamanlı ve `Prefetch::start`'tan önce: "Birlikte aç" ile gelen UDF'nin geçici dosyası silinmesin.
            udf_tab::sweep_udf_tmp(&dir);
            app.state::<sessions::Sessions>().set_data_dir(dir.clone());
            let store = store::Store::load(dir);
            let current = app.package_info().version.to_string();
            app.manage(update::Updates::start(&store, &current, had_data, update_source));
            app.manage(store);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                handle.state::<recovery::Recovery>().sweep_startup();
            });
            let window = app.get_webview_window("main");
            if let Some(w) = &window {
                window_state::restore_and_track(w);
            }
            if let Some(w) = &window {
                windows::activate(app.handle(), w.label());
            }
            if let Some(file) = startup_file {
                // Ölçek, arayüzün layoutPages(zoom 1, devicePixelRatio) değeriyle aynı hesaplanır. Alınamazsa 1.0: yalnız önbellek ıskalar.
                let dpr = window.as_ref().and_then(|w| w.scale_factor().ok()).unwrap_or(1.0);
                if args::is_markdown(&file) {
                    // Önden yükleme yalnız PDF/UDF içindir; Markdown yolu ön yüze bekleyen yol olarak gider.
                    windows::open_path(app.handle(), file.to_string_lossy().into_owned());
                } else {
                    prefetch::Prefetch::start(app.handle(), file, dpr as f32);
                }
            }
            if let Some(w) = window {
                let _ = w.show();
            }
            Ok(())
        })
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), PageLoadEvent::Finished) {
                if webview.label() == "main" {
                    webview.state::<perf::Perf>().window_loaded();
                }
                update::page_loaded(webview.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_document,
            commands::render_page,
            commands::search_pages,
            commands::page_links,
            marks_cmds::page_text,
            marks_cmds::page_marks,
            page_info_cmds::get_page_info,
            page_info_cmds::set_page_info,
            page_info_cmds::preview_page_info,
            page_info_cmds::clear_page_info_preview,
            marks_cmds::apply_mark,
            marks_cmds::add_image,
            marks_cmds::add_image_bytes,
            marks_cmds::list_signatures,
            marks_cmds::save_signature,
            marks_cmds::save_signature_from_path,
            marks_cmds::image_preview,
            marks_cmds::delete_signature,
            marks_cmds::rename_signature,
            redact_cmds::drafts,
            redact_cmds::apply_draft,
            redact_cmds::erase,
            redact_cmds::find_text,
            form_cmds::form_info,
            form_cmds::page_fields,
            form_cmds::set_field,
            form_cmds::save_flattened,
            commands::open_external,
            commands::open_source_code,
            commands::open_license,
            update::update_state,
            update::update_check_now,
            update::update_download,
            update::update_cancel,
            update::update_open_release,
            update::update_take_notes,
            update::update_notes_shown,
            commands::set_generation,
            commands::close_document,
            recovery::recovery_write,
            recovery::recovery_list,
            recovery::recovery_open,
            recovery::recovery_delete,
            recovery::recovery_discard_open,
            md_recovery::md_recovery_write,
            md_recovery::md_recovery_discard,
            md_recovery::md_recovery_open,
            commands::report_first_paint,
            commands::take_startup_document,
            commands::take_pending_paths,
            windows::new_window,
            windows::window_closing,
            windows::window_open,
            windows::update_close_refused,
            windows::update_close_begin,
            windows::window_busy,
            commands::get_settings,
            commands::update_settings,
            backdrop::set_window_backdrop,
            commands::list_recent,
            commands::clear_history,
            commands::update_position,
            commands::document_properties,
            commands::document_fonts,
            edit_cmds::edit_lines,
            edit_cmds::edit_line,
            edit_cmds::apply_pages,
            edit_cmds::undo_pages,
            edit_cmds::redo_pages,
            edit_cmds::add_source,
            edit_cmds::render_ref,
            edit_cmds::save_document,
            edit_cmds::estimate_compressed_size,
            edit_cmds::cancel_estimate,
            edit_cmds::file_status,
            edit_cmds::reload_document,
            edit_cmds::extract_pages,
            edit_cmds::open_workspace,
            edit_cmds::split_pdf,
            edit_cmds::merge_pdfs,
            edit_cmds::reveal_in_folder,
            udf_tab::save_udf_pdf,
            md_tab::md_open,
            md_tab::md_render,
            md_tab::md_image,
            md_tab::md_save,
            md_tab::md_status,
            md_tab::md_save_pdf,
            md_tab::md_resolve_link,
            print::list_printers,
            print::printer_settings,
            print::printer_paper,
            print::printer_caps,
            print::print_document,
            print::cancel_print,
            convert_cmds::convert_files,
            convert_cmds::cancel_convert,
            ocr_cmds::has_scanned_pages,
            ocr_cmds::reading_focus,
            convert_cmds::run_ocr,
            convert_cmds::cancel_ocr,
            convert_cmds::batch_compress,
            convert_cmds::batch_ocr,
            convert_cmds::batch_export,
            convert_cmds::batch_markdown_pdf,
            convert_cmds::office_apps,
            convert_cmds::batch_office_pdf,
            convert_cmds::batch_udf_pdf,
            convert_cmds::probe_images,
            convert_cmds::file_sizes,
            scan_cmds::scan_add,
            scan_cmds::scan_source,
            scan_cmds::scan_preview,
            scan_cmds::scan_thumb,
            scan_cmds::scan_build,
            scan_cmds::scan_cancel,
            scan_cmds::scan_release,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            // Pencereler kapanınca doğrudan çıkılan yol `exit_or_install`dan geçmez.
            if let RunEvent::Exit = event {
                app.state::<ocr_cmds::Readers>().close_all(windows::READERS_LIMIT);
            }
            if let RunEvent::ExitRequested { code: None, api, .. } = event {
                let windows = app.state::<windows::Windows>();
                if windows.defer_exit() {
                    api.prevent_exit();
                } else if windows.install_pending() {
                    // Temizlik çoktan bitmiş: süreç bitmeden kurucu başlatılır.
                    api.prevent_exit();
                    windows::exit_or_install(app);
                }
            }
        });
}
