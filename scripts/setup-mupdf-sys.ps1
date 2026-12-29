# mupdf-sys 0.8.0'ın, içindeki MuPDF 1.28.7 ile değiştirilip yamalanmış kopyasını crates/mupdf-sys-patched içine kurar (klasör git'te tutulmaz).
# Kaynaklar: yerel cargo önbelleğindeki .crate dosyası ve .devtools/downloads içindeki MuPDF kaynağı; ikisinin de sağlama toplamı denetlenir.
# Ağ yalnızca eksik dosya için kullanılır (.crate için bir kez `cargo fetch`, MuPDF kaynağı için bir kez indirme).
# Kurulum geçici bir klasörde yapılır; yalnız eksiksiz bitince eskisinin yerine taşınır. Birden çok kez çalıştırmak güvenlidir.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$name = 'mupdf-sys-0.8.0'
$sha256 = '1c20755e9694e43da4ce8ee2e0211d63883cccd68d314ea4d518c031efee7d8e' # crates.io sağlama toplamı
$mupdfVersion = '1.28.7'
$source = "mupdf-$mupdfVersion-source"
$sourceSha256 = '4052527c5064dc15033f8c2d842665afd409be520c9f52945ef703e5dec9d3ea'
$sourceUrl = "https://github.com/ArtifexSoftware/mupdf-downloads/releases/download/$mupdfVersion/$source.tar.gz"
$sourceFile = Join-Path $root ".devtools/downloads/$source.tar.gz"
$target = Join-Path $root 'crates/mupdf-sys-patched'
$patchDir = Join-Path $root "patches/mupdf-$mupdfVersion"
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }

function Find-Crate {
    Get-ChildItem (Join-Path $cargoHome "registry/cache/*/$name.crate") -ErrorAction SilentlyContinue | Select-Object -First 1
}

$crate = Find-Crate
if (-not $crate) {
    # Tek ağ adımı: yalnızca mupdf-sys'e bağımlı geçici bir projeyle önbelleği doldur.
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "fetch-$name-$PID"
    New-Item -ItemType Directory -Force (Join-Path $tmp 'src') | Out-Null
    "[package]`nname = `"fetch-mupdf-sys`"`nversion = `"0.0.0`"`nedition = `"2021`"`n`n[dependencies]`nmupdf-sys = `"=0.8.0`"`n" | Set-Content (Join-Path $tmp 'Cargo.toml') -Encoding utf8
    '' | Set-Content (Join-Path $tmp 'src/lib.rs')
    Push-Location $tmp
    try { cargo fetch } finally { Pop-Location }
    Remove-Item -Recurse -Force $tmp
    $crate = Find-Crate
    if (-not $crate) { Write-Error "$name.crate indirilemedi."; exit 1 }
}

$actual = (Get-FileHash $crate.FullName -Algorithm SHA256).Hash.ToLower()
if ($actual -ne $sha256) { Write-Error "$name.crate sağlama toplamı tutmuyor: $actual"; exit 1 }

if (-not (Test-Path $sourceFile)) {
    New-Item -ItemType Directory -Force (Split-Path $sourceFile) | Out-Null
    Write-Host "MuPDF kaynağı indiriliyor: $sourceUrl"
    try { Invoke-WebRequest -Uri $sourceUrl -OutFile "$sourceFile.part" }
    catch { Write-Error "MuPDF kaynağı indirilemedi ($sourceUrl): $_" }
    Move-Item "$sourceFile.part" $sourceFile
}
$actual = (Get-FileHash $sourceFile -Algorithm SHA256).Hash.ToLower()
if ($actual -ne $sourceSha256) { Write-Error "MuPDF kaynağının sağlama toplamı tutmuyor; var olan kuruluma dokunulmadı. Dosyayı silip betiği yeniden çalıştırın: $sourceFile ($actual)" }

# Geçici klasör hedefle aynı sürücüde ve kısa adlı: son adım yalnız ad değiştirmedir, yollar da 260 karakteri aşmaz.
$tmpName = "crates/.mupdf-tmp-$PID"
$tmp = Join-Path $root $tmpName
$staged = Join-Path $tmp $name
try {
if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
New-Item -ItemType Directory -Force $tmp | Out-Null

# Git'in GNU tar'ı "C:\..." yolunu uzak makine sanır; Windows'un tar'ı açıkça çağrılır.
$tar = Join-Path $env:SystemRoot 'System32\tar.exe'
& $tar -xzf $crate.FullName -C $tmp
if ($LASTEXITCODE -ne 0 -or -not (Test-Path $staged)) { Write-Error "$name.crate açılamadı." }
# Yalnız bunlar alınmaz (derlemede kullanılmıyor); başka hiçbir şey ayıklanmaz.
$exclude = @('docs', 'platform/java', 'platform/wasm', 'platform/gl', 'platform/x11',
    'resources/fonts/han', 'resources/fonts/droid', 'resources/fonts/noto', 'resources/fonts/sil',
    # Arşivdeki dört sembolik bağ: Windows'ta yetkisiz oluşturulamaz, tar hata verir; derlemede kullanılmazlar.
    'thirdparty/freeglut/progs/test-shapes-gles1/android_toolchain.cmake', 'thirdparty/zxing-cpp/wrappers/python/core',
    'thirdparty/zxing-cpp/wrappers/python/zxing.cmake', 'thirdparty/zxing-cpp/wrappers/rust/core') |
    ForEach-Object { "--exclude=$source/$_" }
& $tar -xzf $sourceFile -C $tmp @exclude
if ($LASTEXITCODE -ne 0 -or -not (Test-Path (Join-Path $tmp "$source/include/mupdf/fitz/version.h"))) { Write-Error "MuPDF kaynağı açılamadı: $sourceFile" }
Remove-Item -Recurse -Force (Join-Path $staged 'mupdf')
Move-Item (Join-Path $tmp $source) (Join-Path $staged 'mupdf')

# Yamaları uygula (yollar crate köküne göredir).
foreach ($p in Get-ChildItem $patchDir -Filter '*.patch' | Sort-Object @{ Expression = {
    switch ($_.Name) {
        'actualtext-strip.patch' { 1 }
        '3a-mupdf.patch' { 2 }
        'save-options-random.patch' { 3 }
        'save-options-estimate-cancel.patch' { 4 }
        'page-info-marked-contents.patch' { 5 }
        'page-info-bake-layer.patch' { 6 }
        'page-info-filter-robustness.patch' { 7 }
        'estimate-memory-jpeg-validation.patch' { 8 }
        'estimate-stream-image-count.patch' { 9 }
        'strict-jpeg-scanlines.patch' { 10 }
        'jpeg-validation-allocation-probe.patch' { 11 }
        'document-writer-close.patch' { 12 }
        'docx-images-png.patch' { 13 }
        'docx-image-extent.patch' { 14 }
        'docx-multipage-images-alpha.patch' { 15 }
        'docx-pagebreak-rotated-images.patch' { 16 }
        'docx-rotated-jpeg-fit.patch' { 17 }
        '18-docx-text-after-images.patch' { 18 }
        'story-wrapper.patch' { 19 }
        'story-text-fidelity.patch' { 20 }
        'story-layout.patch' { 21 }
        'g4-encoder.patch' { 22 }
        'redact-td-leading.patch' { 23 } # bu ve sonrakiler en son: actualtext-strip sonrası süzgeç koduna dayanır
        'redact-sent-position.patch' { 24 }
        'redact-segment-array.patch' { 25 }
        'redact-form-text-state.patch' { 26 }
        'redact-anomaly-counter.patch' { 27 }
        'story-restart-root-crash.patch' { 28 } # story-layout sonrası
        'stext-stroke-widen-once.patch' { 29 }
        'ocr-memory-data.patch' { 30 } # g4-encoder ile aynı build.rs satırlarına dayanır
        'story-no-kern.patch' { 31 } # story-layout ve story-text-fidelity sonrası
        default { 0 }
    }
} }, Name) {
    # MuPDF arşivinin .gitattributes dosyası zararsız uyarılar yazdırır; çıktı yalnız hata olursa gösterilir.
    $output = git apply --ignore-whitespace --directory="$tmpName/$name" $p.FullName 2>&1
    if ($LASTEXITCODE -ne 0) { $output | Write-Host; Write-Error "Yama uygulanamadı: $($p.Name). Var olan kuruluma dokunulmadı." }
}

# Denetim: yamalı satırlar yerinde mi?
$checks = @{
    'mupdf/include/mupdf/fitz/version.h' = "#define FZ_VERSION `"$mupdfVersion`""
    'mupdf/source/pdf/pdf-store.c' = 'if (pdf_get_bound_document(ctx, (pdf_obj *)k0) != pdf_get_bound_document(ctx, (pdf_obj *)k1))'
    'build.rs'                     = @('self.fz_enable("MD", false)', 'cargo:rerun-if-changed=wrapper/pdf_document.c',
        'cargo:rerun-if-changed=mupdf/source/pdf/pdf-image-rewriter.c',
        'cargo:rerun-if-changed=mupdf/source/fitz/output-jpeg.c',
        'cargo:rerun-if-changed=mupdf/source/fitz/random.c',
        'cargo:rerun-if-changed=mupdf/source/pdf/pdf-crypt.c',
        'cargo:rerun-if-changed=mupdf/source/pdf/pdf-interpret.c',
        'cargo:rerun-if-changed=mupdf/source/pdf/pdf-write.c',
        'cargo:rerun-if-changed=mupdf/source/fitz/load-jpeg.c',
        'cargo:rerun-if-changed=wrapper/writer.c',
        'cargo:rerun-if-changed=wrapper/text.c',
        'cargo:rerun-if-changed=wrapper/archive.c',
        'cargo:rerun-if-changed=mupdf/source/fitz/output-docx.c',
        'cargo:rerun-if-changed=mupdf/thirdparty/extract/src/docx.c',
        'cargo:rerun-if-changed=mupdf/thirdparty/extract/src/extract.c',
        'cargo:rerun-if-changed=wrapper/story.c',
        'cargo:rerun-if-changed=wrapper/ccitt.c',
        'cargo:rerun-if-changed=wrapper/ocr.c',
        'cargo:rerun-if-changed=mupdf/source/html/html-layout.c',
        'cargo:rerun-if-changed=mupdf/source/pdf/pdf-font-add.c',
        'cargo:rerun-if-changed=mupdf/source/html/css-apply.c',
        'cargo:rerun-if-changed=mupdf/source/fitz/stext-device.c')
    'wrapper/pdf_document.c'       = @('mupdf_pdf_subset_fonts', 'mupdf_pdf_rewrite_images', 'mupdf_os_random_32', 'pdf_rewrite_images_with_cancel',
        'mupdf_new_buffer_from_pixmap_as_jpeg', 'mupdf_load_tiff_subimage_count',
        'mupdf_load_tiff_info_subimage', 'fz_image *mupdf_load_tiff_subimage(',
        'fz_drop_buffer(ctx, buf)', 'fz_var(buffer);', 'fz_var(image);',
        'mupdf_pdf_filter_yadatas_marked_contents', 'mupdf_pdf_load_page_info_image',
        'check_page_info_jpeg_header', 'mupdf_pdf_measure_document', 'mupdf_pdf_open_document_from_shared',
        'mupdf_jpeg_decodes_cleanly', 'mupdf_jpeg_validation_largest_allocation', 'mupdf_pdf_redact_anomalies_take', 'mupdf_pdf_painted_glyph_in')
    'wrapper/writer.c'             = 'mupdf_document_writer_close'
    'wrapper/text.c'               = 'mupdf_show_string'
    'wrapper/archive.c'            = 'mupdf_read_archive_entry'
    'wrapper/ccitt.c'              = 'mupdf_compress_ccitt_fax_g4'
    'wrapper/ocr.c'                = 'mupdf_ocr_yadatas'
    'mupdf/source/fitz/tessocr.cpp' = 'ocr_yadatas_page'
    'mupdf/thirdparty/tesseract/src/ccutil/errcode.cpp' = 'throw std::runtime_error(msg.str());'
    'wrapper/story.c'              = @('mupdf_new_story', 'mupdf_place_story', 'mupdf_story_positions', 'mupdf_tree_archive_add_data', 'fz_story_restart_key')
    'wrapper/wrapper.h'            = @('mupdf_pdf_rewrite_images', 'mupdf_os_random_32',
        'mupdf_new_buffer_from_pixmap_as_jpeg', 'mupdf_load_tiff_subimage_count',
        'mupdf_load_tiff_info_subimage', 'fz_image *mupdf_load_tiff_subimage(',
        'mupdf_pdf_filter_yadatas_marked_contents', 'mupdf_pdf_load_page_info_image',
        'mupdf_pdf_measure_document', 'mupdf_pdf_open_document_from_shared', 'mupdf_jpeg_decodes_cleanly',
        'mupdf_jpeg_validation_largest_allocation')
    'mupdf/source/pdf/pdf-interpret.c' = @('pdf_filter_yadatas_marked_contents', 'fz_append_byte(ctx, filter->baked_marks, matched)',
        'open_yadatas_contents', 'if (pushed)', 'filter->cut_depth || filter->open_bakes')
    'mupdf/include/mupdf/pdf/image-rewriter.h' = 'pdf_rewrite_images_with_cancel'
    'mupdf/source/pdf/pdf-image-rewriter.c' = @('*cs = target;', '(*image)->bpc == 1', 'cancelled(cancel_data)',
        'fz_var(info);', 'if (pix->alpha)')
    'mupdf/source/fitz/output-jpeg.c' = 'if (quality > 90)'
    'mupdf/source/fitz/load-jpeg.c' = @('fz_jpeg_decodes_cleanly', 'strict_jpeg_message', 'jpeg_finish_decompress(&cinfo)', 'cinfo.scale_denom = 8;')
    'mupdf/source/pdf/pdf-write.c' = @('pdf_write_document_measured', 'measure_image_stream')
    'mupdf/source/fitz/random.c'      = @('#pragma comment(lib, "bcrypt.lib")',
        'BCryptGenRandom(NULL, data',
        'fz_throw(ctx, FZ_ERROR_SYSTEM, "BCryptGenRandom failed")',
        'return; /* Windows: yalnız BCryptGenRandom */')
    'mupdf/source/pdf/pdf-crypt.c'   = @('fz_memrnd(ctx, crypt->key, nelem(crypt->key));',
        'pdf_drop_crypt(ctx, crypt); /* AES-256 kurulumu')
    'mupdf/source/pdf/pdf-subset.c' = 'pdf_subset_fonts_only'
    'mupdf/source/pdf/pdf-op-filter.c' = @('strip_accessibility_text(ctx, tr->mcid_obj)',
        'pdf_dict_gets(ctx, cooked, "YadatasPageInfo")', 'strip_tag_list(ctx, p, p->current_tags)',
        'p->gstate->leading); /* yadatas: '' */', 'p->gstate->leading); /* yadatas: " */', 'adjust = tz != 0 ? adjust / tz : 0;',
        'p->sent_tm = p->seg_end_tm;', '&& gstate->td_sent)', 'if (det != 0)',
        'gstate = send_text_state(ctx, p);', 'inherited_gstate = p->gstate;', 'pdf_redact_anomalies_take(fz_context *ctx)',
        'proc->free_stray_q = !inherited_gstate;', 'note_gsave_in_text(p);', 'note_text_show(p);', 'proc->super.op_EOD = pdf_filter_EOD;', 'A form Do is supported outside text objects only.', 'glyph_ink_box(ctx, fontdesc->font, p->tos.gid, &ink)', 'p->base_removed = remove;', 'on_removed_base(p, at, painted, fontdesc->wmode)')
    'mupdf/source/pdf/pdf-op-run.c' = @('int n, const fz_rect *areas', '!probe && (fx1-fx0 > 1', '(probe && !probe->hit)))', 'probe->depth--;')
    'mupdf/source/fitz/output-docx.c' = @('fz_new_buffer_from_image_as_png', 'fz_var(type);', 'sqrtf(ctm.a * ctm.a', 'image_as_png_with_mask', 'image_transformed', 'hypotf(ctm.a, ctm.b)', 'fz_write_pixmap_as_jpeg(ctx, out, pix, 90, 0)')
    'mupdf/thirdparty/extract/src/docx.c' = @('<a:ext cx=\"%i\"', '(11906 - 2 * 1440) * 635.0', 'resim gibi paragraf olmayan ogeler atlanir')
    'mupdf/thirdparty/extract/src/extract.c' = @('images_t images = *o_images;', '<w:pageBreakBefore/>')
    'mupdf/source/html/html-layout.c' = @('no_ligature_features, nelem(no_ligature_features)', 'fz_story_restart_key', '2 * flow->box->s.layout.em', 'pos.rect.y1 = node->y + node->h;', 'first_entry && box->up && box->up->down == box',
        'walker->no_kern = no_kern;', 'nelem(no_ligature_features) - !walker->no_kern')
    'mupdf/source/html/css-apply.c' = @('Diskten yedek yazi tipi yok', 'style->no_kern = !strcmp(font_variant, "yd-no-kern");')
    'mupdf/source/html/html-imp.h' = 'unsigned int no_kern : 1;'
    'mupdf/source/pdf/pdf-font-add.c' = 'if (table[gid] == 0 && ucs >= 0x20)'
    'mupdf/source/fitz/stext-device.c' = @('(flags & FZ_STEXT_VECTOR_IS_RECTANGLE) ? 0 : sp->exp', 'if (fz_is_valid_rect(sp.leftovers))')
    'mupdf/source/fitz/time.c'     = 'wchar_from_utf8_with_suffix(mode, L''N'')'
    'mupdf/source/fitz/stream-open.c' = 'L"rbN"'
}
foreach ($f in $checks.Keys) {
    foreach ($marker in $checks[$f]) {
        if (-not (Select-String -LiteralPath (Join-Path $staged $f) -SimpleMatch $marker -Quiet)) {
            Write-Error "Yama denetimi başarısız, satır yok: $f ($marker). Var olan kuruluma dokunulmadı."
        }
    }
}
# Olumsuz denetim: bu dizgiler yamalı dosyalarda BULUNMAMALI.
$forbidden = @{
    'mupdf/source/pdf/pdf-image-rewriter.c' = 'pdf_filter_annot_contents' # yeniden yazıcı görünüm akışlarını süzmez
    'mupdf/source/fitz/random.c'            = @('CryptAcquireContextA', 'srand(') # saate bağlı zayıf yedek yok
    'mupdf/thirdparty/tesseract/src/ccutil/errcode.cpp' = 'abort();' # ASSERT_HOST süreci kapatmaz
    'mupdf/source/html/css-apply.c'         = @('fz_open_file', 'fz_try_open_file') # diskten yazı tipi yok
    'mupdf/source/fitz/stext-device.c'      = 'fz_adjust_rect_for_stroke(ctx' # çizgi kutusu iki kez genişletilmez
    'mupdf/source/pdf/pdf-op-filter.c'      = @('mcid_char', 'removed_space', # silinen metnin etiketi strip_tag_list ile kalkar
        'pdf_tos_newline(&p->tos, p->gstate->pending.text.leading)', 'adjust = tx * p->gstate',
        'assert(fabs(') # 1.28.7 konum düzeltmeleri
}
foreach ($f in $forbidden.Keys) {
    foreach ($marker in $forbidden[$f]) {
        if (Select-String -LiteralPath (Join-Path $staged $f) -SimpleMatch $marker -Quiet) {
            Write-Error "Yama denetimi başarısız, olmaması gereken satır var: $f ($marker). Var olan kuruluma dokunulmadı."
        }
    }
}

# Her şey tamam: eskisini kenara al, yenisini yerine taşı; taşıma başarısız olursa eskisi geri döner.
$old = Join-Path $tmp 'old'
if (Test-Path $target) { Move-Item $target $old }
try { Move-Item $staged $target }
catch {
    if (Test-Path $old) { Move-Item $old $target }
    throw
}
}
finally {
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
}
Write-Host "Hazır: $target (yamalı $name, MuPDF $mupdfVersion)"
