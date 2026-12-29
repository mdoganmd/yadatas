#requires -Version 7
# Uydurma UDF örnekleri üretir: tests/fixtures/udf-sentetik/*.udf
# Çalıştır: pwsh -NoProfile -File scripts/make_udf_fixtures.ps1
# İmza yalnız bellekte üretilir: RSA.Create() anahtarları, sertifika deposuna ya da diske yazılmaz, PFX kullanılmaz.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates
using namespace System.Security.Cryptography.Pkcs

param([switch]$OnlyUzun, # -OnlyUzun: imzalı örnekleri (her çalıştırmada yeni anahtar) yeniden üretmeden uzun.udf'ye kadar üretir
    [switch]$OnlyKarar) # -OnlyKarar: yalnız ic-ice-tablo, karar ve imza-bozuk-kodlu; öteki örneklere dokunmaz
$ErrorActionPreference = 'Stop'
$out = Join-Path $PSScriptRoot '..\tests\fixtures\udf-sentetik'
New-Item -ItemType Directory -Force $out | Out-Null
$out = (Resolve-Path $out).Path
$utf8 = [System.Text.UTF8Encoding]::new($false)
$stamp = [DateTimeOffset]::new(2026, 1, 1, 0, 0, 0, [TimeSpan]::Zero)

function Esc([string]$s) { [System.Security.SecurityElement]::Escape($s) }

# ---- ZIP ----
function Write-Udf([string]$name, [hashtable]$entries) {
    $path = Join-Path $out $name
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
    $fs = [System.IO.File]::Create($path)
    $zip = [System.IO.Compression.ZipArchive]::new($fs, [System.IO.Compression.ZipArchiveMode]::Create)
    foreach ($k in 'content.xml', 'documentproperties.xml', 'sign.sgn') {
        if (-not $entries.ContainsKey($k)) { continue }
        $v = $entries[$k]
        $bytes = if ($v -is [byte[]]) { $v } elseif ($v -is [string]) { $utf8.GetBytes($v) } else { throw "Write-Udf: $k must be string or byte[]" }
        $e = $zip.CreateEntry($k, [System.IO.Compression.CompressionLevel]::Optimal)
        $e.LastWriteTime = $stamp
        $s = $e.Open(); $s.Write($bytes, 0, $bytes.Length); $s.Dispose()
    }
    $zip.Dispose(); $fs.Dispose()
}

# ---- content.xml kurucusu: metin tek CDATA'da, öğeler konumla ona bağlanır ----
$script:sb = $null
function New-Doc { $script:sb = [System.Text.StringBuilder]::new() }
function Attrs([hashtable]$a) { ($a.Keys | Sort-Object | ForEach-Object { " $_=`"$(Esc $a[$_])`"" }) -join '' }
function T([string]$s, [hashtable]$a = @{}) { @{ s = $s; tag = 'content'; a = $a } }
function Tab { @{ s = "`t"; tag = 'tab'; a = @{} } }
function Emit-Run($spec, [bool]$last) {
    $s = $spec.s + $(if ($last) { "`n" } else { '' })
    $o = $script:sb.Length; [void]$script:sb.Append($s)
    "<$($spec.tag) startOffset=`"$o`" length=`"$($s.Length)`"$(Attrs $spec.a)/>"
}
function P([hashtable]$pa, [object[]]$specs) {
    if (-not $specs) { $specs = @(T '') }
    $inner = for ($i = 0; $i -lt $specs.Count; $i++) { Emit-Run $specs[$i] ($i -eq $specs.Count - 1) }
    "<paragraph$(Attrs $pa)>$($inner -join '')</paragraph>"
}
function Img([string]$b64) { "<image imageData=`"$b64`" family=`"Times New Roman`" size=`"12`"/>" }
function Tbl([string]$border, [object[]]$rows) {
    $r = foreach ($row in $rows) { '<row>' + (($row | ForEach-Object { "<cell>$_</cell>" }) -join '') + '</row>' }
    "<table border=`"$border`">$($r -join '')</table>"
}
function Doc([string]$elements, [string]$fmt = '1.8', [string]$orient = '1') {
    '<?xml version="1.0" encoding="UTF-8"?>' +
    "<template format_id=`"$fmt`"><content><![CDATA[$($script:sb.ToString())]]></content>" +
    "<properties><pageFormat mediaSizeName=`"1`" leftMargin=`"70.8`" rightMargin=`"56.7`" topMargin=`"56.7`" bottomMargin=`"56.7`" paperOrientation=`"$orient`" headerFOffset=`"20.0`" footerFOffset=`"20.0`"/></properties>" +
    "<elements resolver=`"hvl-default`">$elements</elements>" +
    '<styles><style name="hvl-default" description="Default" family="Dialog" size="12" bold="false" italic="false"/></styles></template>'
}

$tnr = @{ family = 'Times New Roman' }
function B([string]$s) { T $s @{ bold = 'true'; family = 'Times New Roman' } }
function N([string]$s) { T $s $tnr }

# ---- iç içe tablolu "takip talebi": sütun oranları ve sayfadan uzun bir satır ----
function W([string]$s, [hashtable]$pa = @{}) { P $pa @(N $s) }
function SpanTbl([string]$spans, [object[]]$rows, [string]$border = 'borderCell') {
    $r = foreach ($row in $rows) { '<row>' + (($row | ForEach-Object { "<cell>$_</cell>" }) -join '') + '</row>' }
    "<table border=`"$border`" columnSpans=`"$spans`">$($r -join '')</table>"
}
New-Doc
$head = W 'TAKİP TALEBİ (uydurma örnek)' @{ Alignment = '1' }
$r1 = @((W '1'), (SpanTbl '60,140' @(, @((W 'Alacaklı'), (W 'Deneme Örnek, Uydurma Mahallesi Hayali Sokak No: 0 Ankara')))))
$r2 = @((W '2'), (SpanTbl '60,140' @(, @((W 'Borçlu'), (SpanTbl '1,1' @(, @((W 'Hayali Ticaret Limited Şirketi'), (W 'Vergi No: 0000000000'))))))))
$long = (1..70 | ForEach-Object { W "Kalem $_ : uydurma alacak açıklaması, ğüşıöç ĞÜŞİÖÇ, tutarı 1.000,00 TL olup işleyen faiziyle birlikte istenmektedir." }) -join ''
$r3 = @((W '3'), $long)
$tail = W 'Yukarıda yazılı alacağın tahsili talep olunur.'
Write-Udf 'ic-ice-tablo.udf' @{ 'content.xml' = (Doc ($head + (SpanTbl '20,180' @($r1, $r2, $r3)) + $tail)) }

# ---- karar: üst bilgi, numaralı liste, imza bloğu, webID, doğrulama kodu, alt bilgi cümlesi ve sayfa numarası ----
New-Doc
$hdr = '<header startPage="1">' + (W 'Esas No: 2026/000 Karar No: 2026/000' @{ Alignment = '2' }) + '</header>'
$ftr = '<footer pageNumber-fontBold="false" pageNumber-fontItalic="false" pageNumber-fontSize="11" pageNumber-seperator="/">' +
    (W 'Bu belge uydurma bir örnektir; hiçbir hukuki değeri yoktur.' @{ Alignment = '1' }) + '</footer>'
$title = P @{ Alignment = '1' } @(B 'ÖRNEK 0. ASLİYE HUKUK MAHKEMESİ GEREKÇELİ KARAR')
$ts = '90.0:0:0'
$parties = (P @{ TabSet = $ts } @((B 'DAVACI'), (Tab), (N ': Deneme Örnek'))) + (P @{ TabSet = $ts } @((B 'DAVALI'), (Tab), (N ': Hayali Ticaret Limited Şirketi')))
$story = (1..30 | ForEach-Object { W "Dosyadaki uydurma delil $_ incelendi; taraf beyanları ve bilirkişi raporu birlikte değerlendirildi." @{ Alignment = '3'; FirstLineIndent = '28.0' } }) -join ''
$list = (@('Davanın KABULÜNE,', 'Uydurma alacağın davalıdan tahsiline,', 'Yargılama giderlerinin davalıya yükletilmesine,') | ForEach-Object {
        W $_ @{ Numbered = 'true'; ListId = '1'; ListLevel = '1'; SecListTypeLevel1 = 'NUMBER_TYPE_CHAR_SMALL_PARANTHESE'; LeftIndent = '25.0'; Alignment = '3' } }) -join ''
$sig = (P @{ Alignment = '2' } @((N "Kâtip 000000`t`t`tHâkim 000000"))) + (P @{ Alignment = '2' } @((N "e-imzalıdır`t`t`te-imzalıdır")))
$kararXml = (Doc ($hdr + $ftr + $title + $parties + $story + $list + $sig)).Replace('<elements ', '<webID id="UyD0rMa - KoD1234 - OrNeK56 - 7890abc="/><elements ')
$kararProps = '<?xml version="1.0" encoding="UTF-8" standalone="no"?><!DOCTYPE properties SYSTEM "http://java.sun.com/dtd/properties.dtd"><properties><entry key="uyapdogrulamakodu">UyDuRmA00KoD11</entry></properties>'
Write-Udf 'karar.udf' @{ 'content.xml' = $kararXml; 'documentproperties.xml' = $kararProps }
# aynı karar, okunamayan imza dosyasıyla
Write-Udf 'imza-bozuk-kodlu.udf' @{ 'content.xml' = $kararXml; 'documentproperties.xml' = $kararProps; 'sign.sgn' = [byte[]](0x13, 0x37, 0xA5, 0x5A, 0x00, 0xFF) }
if ($OnlyKarar) { Write-Host 'Tamam: ic-ice-tablo.udf, karar.udf, imza-bozuk-kodlu.udf'; exit }

# ---- belgeler ----
function Petition-Doc { New-Doc
    Doc ((P @{ Alignment = '1' } @(B 'ANKARA 1. ASLİYE HUKUK MAHKEMESİ SAYIN HÂKİMLİĞİNE')) +
        (P @{} @()) +
        (P @{ Alignment = '3'; FirstLineIndent = '28.0'; LineSpacing = '0.2' } @(N 'Davacı Ali Veli, uydurma bir dilekçenin gövdesini yazıyor. Bu paragraf iki yana yaslıdır ve ilk satırı içeriden başlar; Türkçe harfler: ğüşıöç ĞÜŞİÖÇ.')) +
        (P @{ Alignment = '3'; FirstLineIndent = '28.0' } @(N 'Yukarıda açıklanan nedenlerle davanın kabulüne karar verilmesini saygılarımla arz ve talep ederim.')) +
        (P @{ Alignment = '2' } @(N 'Davacı vekili Av. Ayşe Yılmaz')))
}

$petitionXml = Petition-Doc
Write-Udf 'duz-dilekce.udf' @{ 'content.xml' = $petitionXml }
Copy-Item -LiteralPath (Join-Path $out 'duz-dilekce.udf') -Destination (Join-Path $out 'Örnek Dilekçe ğüşıöç.udf') -Force

# sekmeli
New-Doc
$ts = '70.0:0:0,140.0:0:0'
$x = Doc ((P @{ TabSet = $ts } @((N 'Davacı'), (Tab), (N ': Ali Veli'))) +
    (P @{ TabSet = $ts } @((N 'Davalı'), (Tab), (N ': Uydurma Anonim Şirketi'))) +
    (P @{ TabSet = $ts } @((N 'Konu'), (Tab), (N ': Alacak davası'))) +
    (P @{} @()) + (P @{ LeftIndent = '280.0' } @(N 'Av. Ayşe Yılmaz')))
Write-Udf 'sekmeli.udf' @{ 'content.xml' = $x }

# PNG (16x17), yalnız bellekte
Add-Type -AssemblyName System.Drawing
$bmp = [System.Drawing.Bitmap]::new(16, 17)
for ($i = 0; $i -lt 16; $i++) { for ($j = 0; $j -lt 17; $j++) { $bmp.SetPixel($i, $j, [System.Drawing.Color]::FromArgb(255, ($i * 16), ($j * 15), 128)) } }
$ms = [System.IO.MemoryStream]::new(); $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
$png = [Convert]::ToBase64String($ms.ToArray())

# tablolu
New-Doc
$cell = { param($s) P @{} @(N $s) }
$t1 = Tbl 'borderCell' @(@((& $cell 'Sol üst'), (& $cell 'Sağ üst')), @((& $cell 'Sol alt'), (& $cell 'Sağ alt')))
$t2 = Tbl 'borderNone' @(, @((& $cell 'Etiket'), (& $cell ': değer')))
Write-Udf 'tablolu.udf' @{ 'content.xml' = (Doc ((P @{} @(N 'Tablo öncesi')) + $t1 + $t2)) }

# resimli
New-Doc
$p1 = P @{ Alignment = '1' } @(N 'Resim aşağıda')
$p2 = (Img $png)
$cellImg = '<paragraph>' + (Img $png) + '</paragraph>'
$t = Tbl 'borderCell' @(, @($cellImg, (P @{} @(N 'Hücre metni'))))
Write-Udf 'resimli.udf' @{ 'content.xml' = (Doc ($p1 + '<paragraph Alignment="1">' + $p2 + '</paragraph>' + $t)) }

# üst/alt bilgi, 3 sayfa
New-Doc
$hdr = '<header startPage="2">' + (P @{ Alignment = '2' } @((T 'Esas No: 2026/123' @{ family = 'Arial'; size = '10' }))) + '</header>'
$ftr = '<footer pageNumber-fontBold="true" pageNumber-fontItalic="false" pageNumber-fontSize="11" pageNumber-seperator="/"/>'
$body = 1..110 | ForEach-Object { P @{ Alignment = '3' } @(N "Madde $_ : Uydurma metin; sayfaları doldurmak için yazılmış bir satırdır, ğüşıöç.") }
Write-Udf 'ust-alt-bilgi.udf' @{ 'content.xml' = (Doc ($hdr + $ftr + ($body -join ''))) }

# uzun: ~89 sayfa (bellek ölçümü, docs/perf/2026-12-5a-olcumu.md)
New-Doc
$long = 1..2300 | ForEach-Object { P @{ Alignment = '3' } @(N "Madde $_ : Uydurma uzun belge; bellek ölçümü için sayfaları doldurmak üzere yazılmış bir paragraftır, ğüşıöç ĞÜŞİÖÇ.") }
Write-Udf 'uzun.udf' @{ 'content.xml' = (Doc ($long -join '')) }
if ($OnlyUzun) { Write-Host 'Tamam: uzun.udf'; exit }

# türkçe
New-Doc
$emoji = [char]::ConvertFromUtf32(0x1F600)
$x = Doc ((P @{} @((N 'Küçük: ğüşıöç, büyük: ĞÜŞİÖÇ; birleşik: ğüşıöçİĞÜŞÖÇ'))) +
    (P @{} @((B 'Kalın'), (T ' italik' @{ italic = 'true' }), (T ' altı çizili' @{ underline = 'true' }), (T ' büyük' @{ size = '20' }))) +
    (P @{} @((N "Gülümse $emoji"), (B 'KALIN ŞEY'), (N ' son'))))
Write-Udf 'turkce.udf' @{ 'content.xml' = $x }

# imza
function New-SignSgn([byte[]]$data, [bool]$detached = $false) {
    $rootKey = [RSA]::Create(2048)
    $issuer = 'CN=Örnek Elektronik Sertifika Hizmet Sağlayıcı'
    $rreq = [CertificateRequest]::new($issuer, $rootKey, [HashAlgorithmName]::SHA256, [RSASignaturePadding]::Pkcs1)
    $rreq.CertificateExtensions.Add([X509BasicConstraintsExtension]::new($true, $false, 0, $true))
    $rreq.CertificateExtensions.Add([X509KeyUsageExtension]::new([X509KeyUsageFlags]::KeyCertSign, $true))
    $root = $rreq.CreateSelfSigned([DateTimeOffset]'2025-01-01', [DateTimeOffset]'2035-01-01')
    $cms = [SignedCms]::new([ContentInfo]::new($data), $detached)
    $people = @(@('Mehmet Demir', 11, 32, 1), @('Zeynep Kaya', 12, 5, 2))
    foreach ($p in $people) {
        $key = [RSA]::Create(2048)
        $req = [CertificateRequest]::new("CN=$($p[0])", $key, [HashAlgorithmName]::SHA256, [RSASignaturePadding]::Pkcs1)
        $req.CertificateExtensions.Add([X509KeyUsageExtension]::new([X509KeyUsageFlags]::DigitalSignature, $true))
        $plain = $req.Create($root, [DateTimeOffset]'2025-06-01', [DateTimeOffset]'2030-06-01', [byte[]](0x10, 0x20, 0x30, $p[3]))
        $cert = [RSACertificateExtensions]::CopyWithPrivateKey($plain, $key)
        $plain.Dispose()
        $signer = [CmsSigner]::new($cert)
        $signer.IncludeOption = [X509IncludeOption]::EndCertOnly
        $signer.SignedAttributes.Add([Pkcs9SigningTime]::new([DateTime]::new(2026, 5, 7, $p[1], $p[2], 0, [DateTimeKind]::Utc))) | Out-Null
        $cms.ComputeSignature($signer, $true)
        $cert.Dispose(); $key.Dispose()
    }
    $bytes = $cms.Encode(); $root.Dispose(); $rootKey.Dispose(); return , $bytes
}

$props = '<?xml version="1.0" encoding="UTF-8" standalone="no"?><!DOCTYPE properties SYSTEM "http://java.sun.com/dtd/properties.dtd"><properties><entry key="uyapdogrulamakodu">AB12CD34</entry><entry key="uyapsicil">SENTETIK-0001</entry></properties>'
$sgn = New-SignSgn ($utf8.GetBytes($petitionXml))
Write-Udf 'iki-imzali.udf' @{ 'content.xml' = $petitionXml; 'documentproperties.xml' = $props; 'sign.sgn' = $sgn }
# UYAP'ın gerçek imzaları ayrık (detached) CMS: eContent yok
$sgnAyrik = New-SignSgn ($utf8.GetBytes($petitionXml)) $true
Write-Udf 'iki-imzali-ayrik.udf' @{ 'content.xml' = $petitionXml; 'documentproperties.xml' = $props; 'sign.sgn' = $sgnAyrik }
Write-Udf 'imza-bozuk.udf' @{ 'content.xml' = $petitionXml; 'sign.sgn' = [byte[]](0x13, 0x37, 0xA5, 0x5A, 0x00, 0xFF, 0x42, 0x99, 0x07, 0xC3) }

# bozuk dosyalar
[System.IO.File]::WriteAllBytes((Join-Path $out 'bozuk-zip.udf'), $utf8.GetBytes('Bu bir ZIP dosyası değil.'))
Write-Udf 'xml-bozuk.udf' @{ 'content.xml' = $petitionXml.Substring(0, $petitionXml.Length * 2 / 3) }

# taşan konum: 2. satır hiçbir parçaya bağlı değil; son parça metnin dışına taşıyor; bir parça tamamen dışarıda
New-Doc
$a = P @{} @(N 'Birinci satır')
[void]$script:sb.Append("Kapsanmayan satır`n")
$o = $script:sb.Length; [void]$script:sb.Append("Son satır`n")
$b = "<paragraph><content startOffset=`"$o`" length=`"9999`" family=`"Times New Roman`"/></paragraph>"
$c = '<paragraph><content startOffset="100000" length="5"/></paragraph>'
Write-Udf 'tasan-konum.udf' @{ 'content.xml' = (Doc ($a + $b + $c)) }

Write-Host "Tamam: $((Get-ChildItem $out -Filter *.udf).Count) dosya"
