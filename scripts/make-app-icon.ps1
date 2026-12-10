# Uygulama simgesini yeniler: marka işareti %90 ölçekte, ortalanmış; şeffaf kare tuvalde `tauri icon` çalıştırır.
# Kullanım: powershell -File scripts/make-app-icon.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$src = Get-Content -Raw -Encoding UTF8 (Join-Path $root 'src/assets/brand/yadatas-isaret.svg')
# Dış <svg> 1000x1000 şeffaf tuval; marka iç <svg> olarak (x=50, genişlik=900) yerleşir. viewBox'ı marka dosyasından gelir.
$inner = $src -replace '(?s)^\s*<svg\b', '<svg x="50" y="50" width="900" height="900"' -replace 'width="1024" height="1024"', ''
$wrap = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000" width="1024" height="1024">' + $inner + '</svg>'
$tmp = Join-Path ([IO.Path]::GetTempPath()) 'yadatas-isaret-90.svg'
Set-Content -Path $tmp -Value $wrap -Encoding UTF8
Push-Location $root
try { npx tauri icon $tmp --output src-tauri/icons; if ($LASTEXITCODE) { throw 'tauri icon basarisiz' } } finally { Pop-Location; Remove-Item $tmp -ErrorAction SilentlyContinue }
# tauri.conf.json yalnız 5 dosyayı listeler; öteki çıktılar (Android, iOS, Square*, StoreLogo, 64x64) silinir.
$ic = Join-Path $root 'src-tauri/icons'
Remove-Item -Recurse -Force (Join-Path $ic 'android'), (Join-Path $ic 'ios') -ErrorAction SilentlyContinue
Remove-Item (Join-Path $ic 'Square*.png'), (Join-Path $ic 'StoreLogo.png'), (Join-Path $ic '64x64.png') -ErrorAction SilentlyContinue
# Saydam kenar boşluğunu ölç (icon.png)
Add-Type -AssemblyName System.Drawing
$bmp = [Drawing.Bitmap]::new((Join-Path $root 'src-tauri/icons/icon.png'))
$w = $bmp.Width; $h = $bmp.Height; $l = $w; $r = 0; $t = $h; $b = 0
for ($y = 0; $y -lt $h; $y++) { for ($x = 0; $x -lt $w; $x++) { if ($bmp.GetPixel($x, $y).A -gt 8) { if ($x -lt $l) { $l = $x }; if ($x -gt $r) { $r = $x }; if ($y -lt $t) { $t = $y }; if ($y -gt $b) { $b = $y } } } }
$bmp.Dispose()
"icon.png ${w}x${h}: bosluk sol=$l ust=$t sag=$($w-1-$r) alt=$($h-1-$b) piksel (hedef %5 = $([math]::Round($w*0.05)))"
