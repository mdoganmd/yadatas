# Yadataş

[Türkçe](README.md)

<p align="center"><img src="src-tauri/icons/128x128@2x.png" alt="Yadataş logo" width="128"></p>

**Yadataş** is a lightweight, plain PDF editor for Windows. Everything runs on your computer; your documents are never sent anywhere.

## Download

[**Download the latest release**](https://github.com/mdoganmd/yadatas/releases/latest) — Windows 10/11, 64-bit.

The installer (`Yadatas_..._x64-setup.exe`) is unsigned. If Windows SmartScreen warns you, choose **More info → Run anyway**. The installer also installs WebView2 if it is missing. If you allow it, Yadataş tells you about new versions itself, and downloads and installs them if you choose.

## What it does

- **Reading:** fast PDF viewing, tabs, thumbnail panel, search, book mode (two facing pages), full screen, printing, dark and light themes.
- **Editing:** annotations (highlight, pen, note, text box, image, signature), form filling, text editing, permanent redaction.
- **Pages and files:** page editing, merge, split, compression, password and permissions, watermark, page numbers, header/footer.
- **OCR:** makes scanned pages permanently searchable (with Tesseract, built in; Turkish and English). When you open a scanned document, its pages are also read in the background: you can select and search the text, and the file does not change. Windows' own recognizer does this; if Windows lacks the package for the chosen language, Tesseract does.
- **Scan:** turns phone photos into one PDF, with detected and straightened page corners.
- **Convert:** Office → PDF (Word, Excel, PowerPoint; needs Microsoft Office installed), UDF → PDF, image → PDF, PDF → image (PNG, JPEG, TIFF), PDF → Word, PDF → text, PDF ↔ Markdown.
- **UYAP UDF:** shows UDF documents read-only and displays their e-signature info.
- **Markdown:** reads `.md` files, edits them with a side-by-side preview, and saves them.

## Screenshots

![PDF view](.github/ekran-pdf.png)

![Annotate tool open (highlighter)](.github/ekran-isaretle.png)

![PDF in book mode](.github/ekran-1-pdf.png)

![Markdown editing](.github/ekran-2-markdown.png)

![Dark theme](.github/ekran-3-koyu.png)

(The screenshots show the Turkish interface; English can be chosen in Settings.)

## Privacy

Your documents and file names are never sent anywhere. If you allow it, Yadataş only checks whether there is a new version (at most once a day; if it cannot connect, it tries again at the next start) and downloads it if you choose. To do this it connects to GitHub and GitHub's file servers, which see your internet (IP) address. Windows may also contact other servers on its own to check certificates. The Windows component that draws the interface (Microsoft WebView2) may also contact Microsoft on its own, regardless of this choice; Yadataş does not start those connections. If you do not allow it, Yadataş connects nowhere unless you press "Check now" or "Update". You can change this in Settings.

Web images in Markdown are not loaded. If you click a web link in a PDF, the address opens in your default browser; you can turn this off in Settings. OCR runs on your computer; nothing is sent. Office → PDF also uses the Office already on your computer.

## Requirements

- Office → PDF needs Microsoft Office installed.

## Building from source

You need: Node.js (tried with 26), Rust (1.99), Git, Python 3 and Visual Studio Build Tools (C++ workload, `v14x` platform toolset).

```powershell
pwsh scripts/setup-dev.ps1        # installs libclang into .devtools/venv, finds the toolset, writes .cargo/config.toml
pwsh scripts/setup-mupdf-sys.ps1  # prepares the patched mupdf-sys
npm ci
npm run tauri build
```

- `setup-dev.ps1` installs nothing system-wide; it only works inside the project folder.
- `setup-mupdf-sys.ps1` takes the `mupdf-sys` 0.8.0 crate from the local cargo cache, replaces the MuPDF inside it with the official 1.28.7 source, applies the patches under `patches/mupdf-1.28.7/` and puts the result in `crates/mupdf-sys-patched`. Both checksums are verified (MuPDF source `mupdf-1.28.7-source.tar.gz`, SHA-256 `4052527c5064dc15033f8c2d842665afd409be520c9f52945ef703e5dec9d3ea`). The network is used only for a missing file: one `cargo fetch` for the crate, and one download of the MuPDF source (69 MB, hash-checked) from the `ArtifexSoftware/mupdf-downloads` repository on GitHub (kept in `.devtools/downloads/`).
- The installer is produced under `target/release/bundle/nsis/`.
- Optional: if `link.exe` hangs during the build, run `cargo` commands with `-j 2`.
- If `CARGO_TARGET_DIR` is set in your environment it overrides the `target-dir` setting in `.cargo/config.toml`; leave it unset.

## License

Yadataş is distributed under the [GNU AGPL-3.0](LICENSE) (because the MuPDF library it uses is AGPL). Copyright: mdoganmd. Licenses of the third-party software it uses are in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). The Outfit font is distributed under the [SIL Open Font License 1.1](src/assets/fonts/OFL.txt).
