# mupdf-sys 0.8.0'ın yamalı kopyasını crates/mupdf-sys-patched içine kurar (klasör git'te tutulmaz).
# Kaynak: yerel cargo önbelleğindeki .crate dosyası; sağlama toplamı crates.io'nunkiyle karşılaştırılır.
# Ağ adımı yalnızca bir tane: .crate önbellekte yoksa geçici bir projede bir kez `cargo fetch` çalışır.
# Her çalıştırmada hedef silinip baştan kurulur; birden çok kez çalıştırmak güvenlidir.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$name = 'mupdf-sys-0.8.0'
$sha256 = '1c20755e9694e43da4ce8ee2e0211d63883cccd68d314ea4d518c031efee7d8e' # crates.io sağlama toplamı
$target = Join-Path $root 'crates/mupdf-sys-patched'
$patchDir = Join-Path $root "patches/$name"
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

# Temiz kopya: önce geçici klasöre aç (Git'in GNU tar'ı "C:\..." yolunu uzak makine sanır; Windows'un tar'ı açıkça çağrılır);
# açma başarılı olunca eski klasör silinip yerine taşınır, başarısızsa eski klasöre dokunulmaz.
$unpack = Join-Path ([IO.Path]::GetTempPath()) "unpack-$name-$PID"
if (Test-Path $unpack) { Remove-Item -Recurse -Force $unpack }
New-Item -ItemType Directory -Force $unpack | Out-Null
& (Join-Path $env:SystemRoot 'System32\tar.exe') -xzf $crate.FullName -C $unpack
if ($LASTEXITCODE -ne 0 -or -not (Test-Path (Join-Path $unpack $name))) { Remove-Item -Recurse -Force $unpack; Write-Error "$name.crate açılamadı."; exit 1 }
if (Test-Path $target) { Remove-Item -Recurse -Force $target }
Move-Item (Join-Path $unpack $name) $target
Remove-Item -Recurse -Force $unpack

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
        default { 0 }
    }
} }, Name) {
    git apply --ignore-whitespace --directory=crates/mupdf-sys-patched $p.FullName
    if ($LASTEXITCODE -ne 0) { Write-Error "Yama uygulanamadı: $($p.Name)"; exit 1 }
}

# Denetim: yamalı satırlar yerinde mi?
$checks = @{
    'mupdf/source/pdf/pdf-store.c' = 'if (pdf_get_bound_document(ctx, (pdf_obj *)k0) != pdf_get_bound_document(ctx, (pdf_obj *)k1))'
    'build.rs'                     = @('cargo:rerun-if-changed=wrapper/pdf_document.c',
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
        'cargo:rerun-if-changed=mupdf/source/html/html-layout.c',
        'cargo:rerun-if-changed=mupdf/source/pdf/pdf-font-add.c',
        'cargo:rerun-if-changed=mupdf/source/html/css-apply.c')
    'wrapper/pdf_document.c'       = @('mupdf_pdf_subset_fonts', 'mupdf_pdf_rewrite_images', 'mupdf_os_random_32', 'pdf_rewrite_images_with_cancel',
        'mupdf_new_buffer_from_pixmap_as_jpeg', 'mupdf_load_tiff_subimage_count',
        'mupdf_load_tiff_info_subimage', 'fz_image *mupdf_load_tiff_subimage(',
        'fz_drop_buffer(ctx, buf)', 'fz_var(buffer);', 'fz_var(image);',
        'mupdf_pdf_filter_yadatas_marked_contents', 'mupdf_pdf_load_page_info_image',
        'check_page_info_jpeg_header', 'mupdf_pdf_measure_document', 'mupdf_pdf_open_document_from_shared',
        'mupdf_jpeg_decodes_cleanly', 'mupdf_jpeg_validation_largest_allocation')
    'wrapper/writer.c'             = 'mupdf_document_writer_close'
    'wrapper/text.c'               = 'mupdf_show_string'
    'wrapper/archive.c'            = 'mupdf_read_archive_entry'
    'wrapper/ccitt.c'              = 'mupdf_compress_ccitt_fax_g4'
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
        'fz_var(info);', 'if (pix->alpha)', 'DPI listesinde bir yer tutar.',
        'dpi = uilist->img[ilist->uimg[info->which++]].dpi;')
    'mupdf/source/fitz/output-jpeg.c' = 'if (quality > 90)'
    'mupdf/source/fitz/load-jpeg.c' = @('fz_jpeg_decodes_cleanly', 'strict_jpeg_message', 'jpeg_finish_decompress(&cinfo)', 'cinfo.scale_denom = 8;')
    'mupdf/source/pdf/pdf-write.c' = @('pdf_write_document_measured', 'measure_image_stream')
    'mupdf/source/fitz/random.c'      = @('#pragma comment(lib, "bcrypt.lib")',
        'BCryptGenRandom(NULL, data', 'fz_memrnd(ctx, (unsigned char *)&value',
        'fz_throw(ctx, FZ_ERROR_SYSTEM, "BCryptGenRandom failed")')
    'mupdf/source/pdf/pdf-crypt.c'   = @('fz_memrnd(ctx, crypt->key, nelem(crypt->key));',
        'pdf_drop_crypt(ctx, crypt); /* AES-256 kurulumu')
    'mupdf/source/pdf/pdf-subset.c' = 'pdf_subset_fonts_only'
    'mupdf/source/pdf/pdf-op-filter.c' = @('strip_accessibility_text(ctx, tr->mcid_obj)',
        'pdf_dict_gets(ctx, cooked, "YadatasPageInfo")')
    'mupdf/source/pdf/pdf-op-run.c' = 'int n, const fz_rect *areas'
    'mupdf/source/fitz/output-docx.c' = @('fz_new_buffer_from_image_as_png', 'fz_var(type);', 'sqrtf(ctm.a * ctm.a', 'image_as_png_with_mask', 'image_transformed', 'hypotf(ctm.a, ctm.b)', 'fz_write_pixmap_as_jpeg(ctx, out, pix, 90, 0)')
    'mupdf/thirdparty/extract/src/docx.c' = @('<a:ext cx=\"%i\"', '(11906 - 2 * 1440) * 635.0', 'resim gibi paragraf olmayan ogeler atlanir')
    'mupdf/thirdparty/extract/src/extract.c' = @('images_t images = *o_images;', '<w:pageBreakBefore/>')
    'mupdf/source/html/html-layout.c' = @('no_ligature_features, nelem(no_ligature_features)', 'fz_story_restart_key', '2 * flow->box->s.layout.em', 'pos.rect.y1 = node->y + node->h;')
    'mupdf/source/html/css-apply.c' = 'Diskten yedek yazi tipi yok'
    'mupdf/source/pdf/pdf-font-add.c' = 'if (table[gid] == 0 && ucs >= 0x20)'
    'mupdf/source/fitz/time.c'     = 'wchar_from_utf8_with_suffix(mode, L''N'')'
    'mupdf/source/fitz/stream-open.c' = 'L"rbN"'
}
foreach ($f in $checks.Keys) {
    foreach ($marker in $checks[$f]) {
        if (-not (Select-String -LiteralPath (Join-Path $target $f) -SimpleMatch $marker -Quiet)) {
            Write-Error "Yama denetimi başarısız: $f ($marker)"
            exit 1
        }
    }
}
if (Select-String -LiteralPath (Join-Path $target 'mupdf/source/pdf/pdf-image-rewriter.c') -SimpleMatch 'pdf_filter_annot_contents' -Quiet) {
    Write-Error "Yama denetimi başarısız: yeniden yazıcı görünüm akışlarını süzüyor."
    exit 1
}
Write-Host "Hazır: $target (yamalı $name)"
