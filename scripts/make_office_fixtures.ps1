# Office -> PDF testleri için örnek dosyaları bu bilgisayardaki Office ile otomasyonla üretir.
# Kendi başlattığı Office kopyalarını kapatır; kullanıcının açık Office'ine dokunmaz.
# Kullanım: pwsh scripts/make_office_fixtures.ps1
$ErrorActionPreference = 'Stop'
$out = Join-Path (Split-Path $PSScriptRoot -Parent) 'tests\fixtures\office'
New-Item -ItemType Directory -Force $out | Out-Null
$pw = 'deneme123'

function Remove-Old($names) {
    foreach ($n in $names) { Remove-Item -LiteralPath (Join-Path $out $n) -ErrorAction SilentlyContinue }
}
Remove-Old 'metin.docx', 'eski.doc', 'metin.rtf', 'metin.odt', 'makrolu.docm', 'sifreli.docx', 'tablo.xlsx', 'bos.xlsx', 'sifreli.xlsx', 'sunum.pptx', 'sifreli.pptx', 'uzun-sunu.pptx', 'bozuk.docx'

# ---- Word ----
$word = New-Object -ComObject Word.Application
try {
    $word.Visible = $false
    $word.DisplayAlerts = 0
    $word.AutomationSecurity = 3

    # Her çağrı yeni belge üretir; içerik: 2 sayfa, 2 "Başlık 1", yorum, izlenen silme ve ekleme.
    function New-WordDoc {
        $doc = $word.Documents.Add()
        $doc.Content.Text = "Birinci Bölüm`rBirinci bölümün gövde metni. Silinecek: SILINEN-METIN sonu.`r"
        $e = $doc.Content; $e.Collapse(0); $e.InsertBreak(7)
        $e = $doc.Content; $e.Collapse(0)
        $e.InsertAfter("İkinci Bölüm`rİkinci bölümün gövde metni.")
        $doc.Paragraphs.Item(1).Range.Style = -2   # wdStyleHeading1
        $p = $doc.Paragraphs | Where-Object { $_.Range.Text -like 'İkinci Bölüm*' } | Select-Object -First 1
        $p.Range.Style = -2
        $doc.Comments.Add($doc.Paragraphs.Item(2).Range, 'YORUM-METNI') | Out-Null
        $doc.TrackRevisions = $true
        $r = $doc.Content
        if (-not $r.Find.Execute('SILINEN-METIN')) { throw 'SILINEN-METIN bulunamadı' }
        $r.Delete() | Out-Null
        $r = $doc.Content; $r.Collapse(0); $r.InsertAfter(' EKLENEN-METIN')
        $doc.TrackRevisions = $false
        if ($doc.ComputeStatistics(2) -ne 2) { throw "metin.docx 2 sayfa değil: $($doc.ComputeStatistics(2))" }
        return $doc
    }

    $doc = New-WordDoc
    $doc.SaveAs2([ref](Join-Path $out 'metin.docx'), [ref]16)
    $doc.SaveAs2([ref](Join-Path $out 'eski.doc'), [ref]0)
    $doc.SaveAs2([ref](Join-Path $out 'metin.rtf'), [ref]6)
    $doc.SaveAs2([ref](Join-Path $out 'metin.odt'), [ref]23)
    $doc.SaveAs2([ref](Join-Path $out 'makrolu.docm'), [ref]13)
    $doc.Close([ref]0)

    $doc = $word.Documents.Add()
    $doc.Content.Text = 'Şifreli belge.'
    $doc.Password = $pw
    $doc.SaveAs2([ref](Join-Path $out 'sifreli.docx'), [ref]16)
    $doc.Close([ref]0)
}
finally {
    $word.Quit(0)
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($word)
}

# ---- Excel ----
$xl = New-Object -ComObject Excel.Application
try {
    $xl.DisplayAlerts = $false
    $xl.AutomationSecurity = 3

    $wb = $xl.Workbooks.Add()
    while ($wb.Worksheets.Count -lt 3) { [void]$wb.Worksheets.Add([Type]::Missing, $wb.Worksheets.Item($wb.Worksheets.Count)) }
    $wb.Worksheets.Item(1).Name = 'Birinci'; $wb.Worksheets.Item(1).Range('A1').Value2 = 'SAYFA-BIR'
    $wb.Worksheets.Item(2).Name = 'İkinci'; $wb.Worksheets.Item(2).Range('A1').Value2 = 'SAYFA-IKI'
    $wb.Worksheets.Item(3).Name = 'Gizli'; $wb.Worksheets.Item(3).Range('A1').Value2 = 'GIZLI-SAYFA'
    $wb.Worksheets.Item(3).Visible = 0   # xlSheetHidden
    $wb.SaveAs((Join-Path $out 'tablo.xlsx'), 51)
    $wb.Close($false)

    $wb = $xl.Workbooks.Add()
    while ($wb.Worksheets.Count -gt 1) { $wb.Worksheets.Item(2).Delete() }
    $wb.SaveAs((Join-Path $out 'bos.xlsx'), 51)
    $wb.Close($false)

    $wb = $xl.Workbooks.Add()
    $wb.Worksheets.Item(1).Range('A1').Value2 = 'Şifreli çalışma kitabı'
    $wb.SaveAs((Join-Path $out 'sifreli.xlsx'), 51, $pw)
    $wb.Close($false)
}
finally {
    $xl.Quit()
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($xl)
}

# ---- PowerPoint ----
# PowerPoint tek kopyalı çalışır: kullanıcının PowerPoint'i açıksa betik durur (onun örneğine dokunulmaz).
if (Get-Process POWERPNT -ErrorAction SilentlyContinue) { throw 'PowerPoint açık; kapatıp yeniden çalıştırın.' }
$pp = New-Object -ComObject PowerPoint.Application
try {
    $pres = $pp.Presentations.Add(0)
    $layout = $pres.SlideMaster.CustomLayouts.Item(2)
    $texts = 'SLAYT-BIR', 'GIZLI-SLAYT', 'SLAYT-UC'
    for ($i = 1; $i -le 3; $i++) {
        $s = $pres.Slides.AddSlide($i, $layout)
        $s.Shapes.Item(1).TextFrame.TextRange.Text = $texts[$i - 1]
        $s.NotesPage.Shapes.Placeholders.Item(2).TextFrame.TextRange.Text = 'NOT-METNI'
    }
    $pres.Slides.Item(2).SlideShowTransition.Hidden = -1
    $pres.SaveAs((Join-Path $out 'sunum.pptx'), 24)
    $pres.Close()

    $pres = $pp.Presentations.Add(0)
    $s = $pres.Slides.AddSlide(1, $pres.SlideMaster.CustomLayouts.Item(2))
    $s.Shapes.Item(1).TextFrame.TextRange.Text = 'Şifreli sunu'
    $pres.Password = $pw
    $pres.SaveAs((Join-Path $out 'sifreli.pptx'), 24)
    $pres.Close()

    # Uzun sunu: zaman aşımı testinde dönüşüm sınırdan kat kat uzun sürsün.
    $pres = $pp.Presentations.Add(0)
    $layout = $pres.SlideMaster.CustomLayouts.Item(2)
    for ($i = 1; $i -le 300; $i++) {
        $s = $pres.Slides.AddSlide($i, $layout)
        $s.Shapes.Item(1).TextFrame.TextRange.Text = "Slayt $i"
        $s.Shapes.Item(2).TextFrame.TextRange.Text = ('Zaman aşımı denemesi için düz metin. ' * 15)
    }
    $pres.SaveAs((Join-Path $out 'uzun-sunu.pptx'), 24)
    $pres.Close()
}
finally {
    $pp.Quit()
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($pp)
}

# ---- Bozuk dosya: sabit tohumlu rastgele baytlar ("PK" ya da OLE başlığıyla başlamaz) ----
$rnd = New-Object System.Random 4242
$bytes = New-Object byte[] 4096
$rnd.NextBytes($bytes)
$bytes[0] = 0x13
[IO.File]::WriteAllBytes((Join-Path $out 'bozuk.docx'), $bytes)

Get-ChildItem $out | Select-Object Name, Length
