# Compila Rust-Movee en modo release y deja el ejecutable en dist\RustMovee.exe
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot ".cargo-target"

Write-Host "== Comprobando el codigo ==" -ForegroundColor Cyan
cargo check

Write-Host "== Compilando en modo release (puede tardar unos minutos) ==" -ForegroundColor Cyan
cargo build --release

New-Item -ItemType Directory -Force (Join-Path $PSScriptRoot "dist") | Out-Null
$exe = Join-Path $PSScriptRoot ".cargo-target\release\RustMovee.exe"
Copy-Item $exe (Join-Path $PSScriptRoot "dist\RustMovee.exe") -Force

$mb = [math]::Round((Get-Item (Join-Path $PSScriptRoot "dist\RustMovee.exe")).Length / 1MB, 2)
Write-Host ""
Write-Host "Listo: dist\RustMovee.exe ($mb MB)" -ForegroundColor Green
Write-Host "Prueba el motor con:  .\dist\RustMovee.exe --self-test" -ForegroundColor Green
