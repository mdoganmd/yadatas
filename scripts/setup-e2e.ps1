# Uçtan uca test ortamını denetler. Hiçbir şey indirmez; eksik varsa ne yapılacağını yazar ve sıfırdan farklı kodla çıkar.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$bad = $false

$td = Join-Path $env:USERPROFILE ".cargo\bin\tauri-driver.exe"
if (-not (Test-Path $td)) { Write-Host "EKSIK: tauri-driver. Kurmak icin: cargo install tauri-driver --locked"; $bad = $true }

$pv = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv
if (-not $pv) { Write-Host "WebView2 surumu okunamadi."; $bad = $true }
else {
  $major = $pv.Split(".")[0]
  $ed = Join-Path $root ".devtools\msedgedriver\msedgedriver.exe"
  $have = $null
  if (Test-Path $ed) { $have = ((& $ed --version) -split " ")[3] }
  if (-not $have -or $have.Split(".")[0] -ne $major) {
    Write-Host "EKSIK/UYUMSUZ: msedgedriver. WebView2 $pv icin $major. ana surum gerekli."
    Write-Host "Microsoft'un Edge WebDriver sayfasindan ($pv veya ayni ana surum) elle indirip msedgedriver.exe dosyasini $root\.devtools\msedgedriver\ altina koyun."
    $bad = $true
  } else { Write-Host "msedgedriver $have, WebView2 ${pv}: uyumlu." }
}

if (Get-Process -Name Yadatas -ErrorAction SilentlyContinue) {
  Write-Host "Yadatas.exe zaten calisiyor. Tek kopya eklentisi kimlige gore calisir; testler acik uygulamaya sekme ekler. Once uygulamayi kapatin."
  $bad = $true
}
Write-Host "Not: testler WebView2 profilini %LOCALAPPDATA%\dev.mdogan.yadatas\EBWebView altinda kullanir (--data-dir'e tasinmaz)."
if ($bad) { exit 1 }
Write-Host "Tamam."
