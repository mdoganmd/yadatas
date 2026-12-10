# Kullanım: pwsh scripts/perf-first-page.ps1 -Exe target/release/Yadatas.exe [-Runs 5] [-Baseline <önceki sürümün Yadatas.exe'si>]
# -Files ile ölçülecek dosyalar (tests/fixtures altında göreli) değiştirilebilir. Her dosya için uygulamayı --perf-log ile Runs kez başlatır; ilk başlatma (ısınma) atılır.
# -Baseline verilirse iki sürüm aynı turda dönüşümlü ölçülür (A, B, A, B ...); iki ortanca ve fark yazılır.
param([Parameter(Mandatory)][string]$Exe, [int]$Runs = 5, [string]$Baseline, [string[]]$Files = @('small.pdf', 'report.pdf', 'generated\scan.pdf'))
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
if ($Baseline) { $Baseline = (Resolve-Path $Baseline).Path }
$fx = Join-Path $PSScriptRoot '..\tests\fixtures' | Resolve-Path
$files = $Files | ForEach-Object { $_ -split ',' }   # `pwsh -File ... -Files a.pdf,b.pdf` virgüllü değeri tek dize olarak verir
$fail = $false
function Med($a) { $s = $a | Sort-Object; $n = $s.Count; if ($n % 2) { $s[($n - 1) / 2] } else { ($s[$n / 2 - 1] + $s[$n / 2]) / 2 } }

# Tek başlatma: ölçüm kaydını döndürür; geçersizse $null.
function Run-Once($exe, $path, $f, $i) {
    $out = Join-Path ([IO.Path]::GetTempPath()) 'pdfapp-perf.json'
    $data = Join-Path ([IO.Path]::GetTempPath()) 'pdfapp-perf-data'
    Remove-Item $out -ErrorAction SilentlyContinue
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue   # ölçüm kullanıcının geçmişine dokunmaz
    $p = Start-Process -FilePath $exe -ArgumentList @("`"$path`"", '--perf-log', "`"$out`"", '--data-dir', "`"$data`"") -PassThru
    if (-not $p.WaitForExit(30000)) { $p.Kill(); throw "$f : uygulama 30 sn icinde kapanmadi" }
    if ($p.ExitCode -ne 0) { throw "$f : uygulama cikis kodu $($p.ExitCode)" }
    if (-not (Test-Path $out)) { throw "$f : olcum dosyasi yazilmadi" }
    $r = Get-Content $out -Raw | ConvertFrom-Json
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item $out -ErrorAction SilentlyContinue
    if ($null -eq $r.start_to_first_paint_ms -or $null -eq $r.start_to_window_ms -or $null -eq $r.open_ms) {
        Write-Host "$f : deneme $i gecersiz (eksik/null deger), medyana katilmadi"; return $null
    }
    return $r
}

foreach ($f in $files) {
    $path = Join-Path $fx $f
    if (-not (Test-Path $path)) {
        if ($f -eq 'report.pdf') { throw 'report.pdf yok: hiz hedefi olculemedi' }
        Write-Host "$f yok, atlandi"
        continue
    }
    $rowsA = @(); $rowsB = @()
    foreach ($i in 0..$Runs) {   # 0. deneme ısınmadır
        $a = Run-Once $Exe $path $f $i
        $b = if ($Baseline) { Run-Once $Baseline $path $f $i } else { $null }
        if ($i -eq 0) { continue }
        if ($a) { $rowsA += $a }
        if ($b) { $rowsB += $b }
    }
    if ($rowsA.Count -eq 0) { throw "$f : gecerli deneme yok" }
    $fp = $rowsA.start_to_first_paint_ms
    $med = Med $fp
    '{0,-20} ilk cizim ortanca {1,7:N1} ms  en kucuk {2,7:N1}  en buyuk {3,7:N1}  | pencere ort. {4:N1}  acma ort. {5:N1}' -f $f, $med, ($fp | Measure-Object -Minimum).Minimum, ($fp | Measure-Object -Maximum).Maximum, (Med $rowsA.start_to_window_ms), (Med $rowsA.open_ms)
    if ($Baseline) {
        if ($rowsB.Count -eq 0) { throw "$f : onceki surum icin gecerli deneme yok" }
        $fpB = $rowsB.start_to_first_paint_ms
        $medB = Med $fpB
        '{0,-20} onceki surum ortanca {1,7:N1} ms  en kucuk {2,7:N1}  en buyuk {3,7:N1}  | fark (yeni - onceki) {4:N1} ms' -f $f, $medB, ($fpB | Measure-Object -Minimum).Minimum, ($fpB | Measure-Object -Maximum).Maximum, ($med - $medB)
    }
    if ($f -eq 'report.pdf' -and $med -gt 525) { $fail = $true }
}
if ($fail) { Write-Host 'HEDEF TUTMADI: report.pdf ortanca > 525 ms'; exit 1 }
