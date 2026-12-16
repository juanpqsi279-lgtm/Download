$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$crateDir = Join-Path $repoRoot "desktop-rust"
$releaseDir = Join-Path $crateDir "target\release"
$exePath = Join-Path $releaseDir "exclaim-download-rust.exe"

if (-not (Test-Path $exePath)) {
    Write-Host "Compilando !Download Beta (Rust + Tauri v2) en modo release..." -ForegroundColor Cyan
    $mingwBin = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*" -Recurse -Filter "dlltool.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\mingw64\\bin\\" } |
        Select-Object -First 1 -ExpandProperty DirectoryName
    if ($mingwBin) { $env:PATH = "$mingwBin;$env:PATH" }
    Push-Location $crateDir
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "Fallo la compilacion de desktop-rust" }
    } finally {
        Pop-Location
    }
}

$loaderDst = Join-Path $releaseDir "WebView2Loader.dll"
if (-not (Test-Path $loaderDst)) {
    $loaderSrc = Get-ChildItem -Path (Join-Path $releaseDir "build") -Recurse -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\x64\\" } |
        Select-Object -First 1
    if ($loaderSrc) {
        Copy-Item $loaderSrc.FullName $loaderDst -Force
    }
}

Write-Host "Iniciando !Download Beta Rust + Tauri v2..." -ForegroundColor Green
Start-Process -FilePath $exePath -WorkingDirectory $repoRoot
