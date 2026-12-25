# Yadataş

[English](README.en.md)

<p align="center"><img src="src-tauri/icons/128x128@2x.png" alt="Yadataş logosu" width="128"></p>

**Yadataş**, Windows için hafif ve sade bir PDF düzenleyicisidir. Her şey bilgisayarınızda çalışır; belgeniz hiçbir yere gönderilmez.

## İndir

[**Son sürümü indir (Releases)**](https://github.com/mdoganmd/yadatas/releases/latest) — Windows 10/11, 64 bit.

Kurulum dosyası (`Yadatas_..._x64-setup.exe`) imzasızdır; Windows SmartScreen uyarı verirse **Ek bilgi → Yine de çalıştır** deyin. Bilgisayarınızda WebView2 yoksa kurulum onu da kurar. İzin verirseniz Yadataş yeni sürümleri kendisi bildirir; siz isterseniz indirip kurar.

## Neler yapar

- **Okuma:** hızlı PDF görüntüleme, sekmeler, küçük resim paneli, arama, kitap modu (karşılıklı iki sayfa), tam ekran, yazdırma, koyu ve açık tema.
- **Düzenleme:** işaretleme (vurgu, kalem, not, metin kutusu, görsel, imza), form doldurma, metin düzenleme, kalıcı silme (karartma).
- **Sayfa ve dosya işleri:** sayfa düzenleme, birleştirme, bölme, sıkıştırma, parola ve izinler, filigran, sayfa numarası, üst/alt bilgi.
- **OCR:** taranmış sayfaları kalıcı olarak aranabilir yapar (programın içindeki Tesseract ile; Türkçe ve İngilizce). Taranmış belge açılınca sayfalar arka planda da okunur: metni seçip arayabilirsiniz, dosya değişmez. Bunu Windows'un kendi tanıyıcısı yapar; Windows'ta seçili dilin paketi yoksa Tesseract.
- **Tarama:** telefon fotoğraflarından, köşeleri bulunmuş ve düzeltilmiş sayfalarla tek PDF.
- **Dönüştürme:** Office → PDF (Word, Excel, PowerPoint; bilgisayarda Microsoft Office kuruluysa), UDF → PDF, görsel → PDF, PDF → görsel (PNG, JPEG, TIFF), PDF → Word, PDF → metin, PDF ↔ Markdown.
- **UYAP UDF:** UDF belgelerini salt okunur olarak görüntüler ve e-imza bilgisini gösterir.
- **Markdown:** `.md` dosyalarını okur, yan yana önizlemeyle düzenler ve kaydeder.

## Ekran görüntüleri

![PDF görünümü](.github/ekran-pdf.png)

![İşaretle aracı açık (vurgulayıcı)](.github/ekran-isaretle.png)

![Kitap modunda PDF](.github/ekran-1-pdf.png)

![Markdown düzenleme](.github/ekran-2-markdown.png)

![Koyu tema](.github/ekran-3-koyu.png)

## Gizlilik

Belgeleriniz ve dosya adlarınız hiçbir yere gönderilmez. İzin verirseniz Yadataş yalnız yeni sürüm olup olmadığına bakar (günde en çok bir kez; bağlanamazsa sonraki açılışta yeniden dener) ve siz isterseniz indirir. Bunun için GitHub'a ve GitHub'ın dosya sunucularına bağlanır; bu sunucular internet adresinizi (IP) görür. Windows da sertifika denetimi için kendiliğinden başka sunuculara bağlanabilir. Arayüzü çizen Windows bileşeni (Microsoft WebView2) de bu izinden bağımsız olarak Microsoft'a kendiliğinden bağlanabilir; bunu Yadataş başlatmaz. İzin vermezseniz Yadataş, siz "Şimdi denetle" ya da "Güncelle" düğmesine basmadıkça hiçbir yere bağlanmaz. İzni Ayarlar'dan değiştirebilirsiniz.

Markdown'daki web resimleri yüklenmez. Bir PDF'teki web bağlantısına tıklarsanız adres varsayılan tarayıcınızda açılır; bunu Ayarlar'dan kapatabilirsiniz. OCR bilgisayarınızda çalışır; hiçbir şey gönderilmez. Office → PDF de bilgisayarınızdaki Office ile çalışır.

## Gereksinimler

- Office → PDF için Microsoft Office kurulu olmalıdır.

## Kaynaktan derleme

Gerekenler: Node.js (26 ile denendi), Rust (1.99), Git, Python 3 ve Visual Studio Build Tools (C++ iş yükü, `v14x` platform araç takımı).

```powershell
pwsh scripts/setup-dev.ps1        # .devtools/venv içine libclang kurar, araç takımını bulur, .cargo/config.toml yazar
pwsh scripts/setup-mupdf-sys.ps1  # yamalı mupdf-sys'i hazırlar
npm ci
npm run tauri build
```

- `setup-dev.ps1` sisteme bir şey kurmaz; yalnız proje klasöründe çalışır.
- `setup-mupdf-sys.ps1`, `mupdf-sys` 0.8.0 crate'ini yerel cargo önbelleğinden alır, içindeki MuPDF'i resmi 1.28.7 kaynağıyla değiştirir, `patches/mupdf-1.28.7/` altındaki yamaları uygular ve sonucu `crates/mupdf-sys-patched` içine koyar. İkisinin de sağlama toplamı denetlenir (MuPDF kaynağı `mupdf-1.28.7-source.tar.gz`, SHA-256 `4052527c5064dc15033f8c2d842665afd409be520c9f52945ef703e5dec9d3ea`). Ağ yalnız eksik dosya için kullanılır: crate için bir kez `cargo fetch`, MuPDF kaynağı için GitHub'daki `ArtifexSoftware/mupdf-downloads` deposundan bir kez indirme (69 MB, sağlama toplamı denetlenir) (`.devtools/downloads/` içinde saklanır).
- Kurulum dosyası `target/release/bundle/nsis/` altında oluşur.
- İsteğe bağlı: derleme sırasında `link.exe` takılırsa `cargo` komutlarını `-j 2` ile çalıştırın.
- Ortamda `CARGO_TARGET_DIR` tanımlıysa `.cargo/config.toml` içindeki `target-dir` ayarını geçersiz kılar; tanımlı bırakmayın.

## Lisans

Yadataş, [GNU AGPL-3.0](LICENSE) lisansıyla dağıtılır (kullandığı MuPDF kitaplığı AGPL olduğu için). Telif: mdoganmd. Kullanılan üçüncü taraf yazılımların lisansları [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) dosyasındadır. Outfit yazı tipi [SIL Open Font License 1.1](src/assets/fonts/OFL.txt) ile dağıtılır.
