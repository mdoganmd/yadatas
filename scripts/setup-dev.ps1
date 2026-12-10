# Sisteme hiçbir şey kurmaz; yalnızca .devtools/venv ve .cargo/config.toml üretir.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

# Visual Studio Build Tools araç takımı (v14x): iki Program Files kökünde de aranır.
$roots = @($env:ProgramFiles, ${env:ProgramFiles(x86)}) | Where-Object { $_ }
$toolset = $roots | ForEach-Object {
    Get-ChildItem "$_\Microsoft Visual Studio\*\BuildTools\MSBuild\Microsoft\VC\*\Platforms\x64\PlatformToolsets\*" -Directory -ErrorAction SilentlyContinue
} | Where-Object { $_.Name -match '^v14\d$' } | Sort-Object Name -Descending | Select-Object -First 1
if (-not $toolset) {
    Write-Error "Eksik: Visual Studio Build Tools (C++ iş yükü, platform araç takımı v14x) bulunamadı."
    exit 1
}

if (-not (Get-Command python -ErrorAction SilentlyContinue)) {
    Write-Error "Eksik: Python 3 bulunamadı."
    exit 1
}
if (-not (Test-Path .devtools/venv)) { python -m venv .devtools/venv }
& .devtools/venv/Scripts/python -m pip install --quiet libclang pymupdf
if ($LASTEXITCODE -ne 0) { Write-Error "libclang/pymupdf kurulamadı."; exit 1 }

New-Item -ItemType Directory -Force .cargo | Out-Null
@"
[build]
target-dir = "target"

[env]
MUPDF_MSVC_PLATFORM_TOOLSET = "$($toolset.Name)"
LIBCLANG_PATH = { value = ".devtools/venv/Lib/site-packages/clang/native", relative = true }
"@ | Set-Content .cargo/config.toml -Encoding utf8
Write-Host "Hazır: araç takımı $($toolset.Name)"
