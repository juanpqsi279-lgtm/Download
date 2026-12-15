param(
    [string]$Version = "2.0.0-beta.1",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$repoRoot = Split-Path -Parent $PSScriptRoot
$crateDir = Join-Path $repoRoot "desktop-rust"
$releaseDir = Join-Path $crateDir "target\release"
$releaseExe = Join-Path $releaseDir "exclaim-download-rust.exe"
$stageDir = Join-Path $repoRoot "dist\beta-rust-stage"
$stageBinDir = Join-Path $stageDir "bin"
$repoBinDir = Join-Path $repoRoot "bin"
$issPath = Join-Path $repoRoot "installer-rust-beta.iss"

function Download-File {
    param(
        [Parameter(Mandatory = $true)][string]$Url,
        [Parameter(Mandatory = $true)][string]$DestPath
    )
    $curlCmd = Get-Command curl.exe -ErrorAction SilentlyContinue
    if ($curlCmd) {
        & $curlCmd.Source -fSL --retry 3 $Url -o $DestPath
        if ($LASTEXITCODE -eq 0 -and (Test-Path $DestPath)) {
            return
        }
    }
    Invoke-WebRequest -Uri $Url -OutFile $DestPath -UseBasicParsing
    if (-not (Test-Path $DestPath)) {
        throw "No se pudo descargar $Url"
    }
}

function Find-Iscc {
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )
    foreach ($cand in $candidates) {
        if (Test-Path $cand) { return $cand }
    }
    return $null
}

if (-not $SkipBuild -or -not (Test-Path $releaseExe)) {
    Write-Host "[1/5] Compilando desktop-rust en modo release..." -ForegroundColor Cyan
    $mingwBin = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*" -Recurse -Filter "dlltool.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\mingw64\\bin\\" } |
        Select-Object -First 1 -ExpandProperty DirectoryName
    if ($mingwBin) { $env:PATH = "$mingwBin;$env:PATH" }
    Push-Location $crateDir
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) {
            throw "Falló cargo build --release"
        }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "[1/5] Reutilizando binario release existente: $releaseExe" -ForegroundColor Cyan
}

if (-not (Test-Path $releaseExe)) {
    throw "No se encontró el binario release: $releaseExe"
}

Write-Host "[2/5] Preparando staging en $stageDir..." -ForegroundColor Cyan
if (Test-Path $stageDir) {
    Remove-Item -Path $stageDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stageDir, $stageBinDir | Out-Null

$stagedExe = Join-Path $stageDir "!Download Beta.exe"
Copy-Item -Path $releaseExe -Destination $stagedExe -Force

$loaderSrc = Join-Path $releaseDir "WebView2Loader.dll"
if (-not (Test-Path $loaderSrc)) {
    $foundLoader = Get-ChildItem -Path (Join-Path $releaseDir "build") -Recurse -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\x64\\" } |
        Select-Object -First 1
    if ($foundLoader) {
        $loaderSrc = $foundLoader.FullName
    }
}
if (-not (Test-Path $loaderSrc)) {
    throw "No se encontró WebView2Loader.dll junto al binario release ni en target\release\build."
}
Copy-Item -Path $loaderSrc -Destination (Join-Path $stageDir "WebView2Loader.dll") -Force

Copy-Item -Path (Join-Path $repoRoot "static") -Destination (Join-Path $stageDir "static") -Recurse -Force

Write-Host "[3/5] Copiando binarios auxiliares (ffmpeg, ffprobe, deno, yt-dlp)..." -ForegroundColor Cyan
foreach ($binName in @("ffmpeg.exe", "ffprobe.exe", "deno.exe")) {
    $src = Join-Path $repoBinDir $binName
    if (-not (Test-Path $src)) {
        throw "Falta $src para empaquetar el instalador."
    }
    Copy-Item -Path $src -Destination (Join-Path $stageBinDir $binName) -Force
}

$stagedYtDlp = Join-Path $stageBinDir "yt-dlp.exe"
$cachedYtDlp = Join-Path $repoBinDir "yt-dlp.exe"
$usedCachedYtDlp = $false
if (Test-Path $cachedYtDlp) {
    $item = Get-Item $cachedYtDlp
    if ($item.Length -gt 5MB) {
        & $cachedYtDlp --version | Out-Null
        if ($LASTEXITCODE -eq 0) {
            Copy-Item -Path $cachedYtDlp -Destination $stagedYtDlp -Force
            $usedCachedYtDlp = $true
        }
    }
}
if (-not $usedCachedYtDlp) {
    Write-Host "Descargando yt-dlp.exe oficial standalone..." -ForegroundColor Yellow
    Download-File -Url "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe" -DestPath $stagedYtDlp
}

Write-Host "[4/5] Verificando binarios en staging..." -ForegroundColor Cyan
$tmpOut = Join-Path $env:TEMP ("exclaim_self_" + [guid]::NewGuid().ToString("N") + ".txt")
try {
    $proc = Start-Process -FilePath $stagedExe -ArgumentList "--self-check" -Wait -PassThru -NoNewWindow -RedirectStandardOutput $tmpOut
    $selfCheckOut = if (Test-Path $tmpOut) { (Get-Content $tmpOut -Raw).Trim() } else { "" }
    if ($proc.ExitCode -ne 0 -or -not ($selfCheckOut -match "RUST-BETA SELF-CHECK OK")) {
        throw "Falló --self-check del binario en staging (ExitCode=$($proc.ExitCode)): $selfCheckOut"
    }
    Write-Host "  $selfCheckOut" -ForegroundColor Green
} finally {
    Remove-Item $tmpOut -ErrorAction SilentlyContinue
}

foreach ($check in @(
    @{ Name = "yt-dlp.exe"; Arg = "--version" },
    @{ Name = "ffmpeg.exe"; Arg = "-version" },
    @{ Name = "ffprobe.exe"; Arg = "-version" },
    @{ Name = "deno.exe"; Arg = "--version" }
)) {
    $binPath = Join-Path $stageBinDir $check.Name
    $lines = & $binPath $check.Arg 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "Falló la verificación de $($check.Name) ($LASTEXITCODE)"
    }
    $firstLine = ($lines | Select-Object -First 1)
    Write-Host "  $($check.Name): $firstLine" -ForegroundColor Gray
}

Write-Host "[5/5] Compilando instalador con Inno Setup 6..." -ForegroundColor Cyan
$iscc = Find-Iscc
if (-not $iscc) {
    throw "No se encontró ISCC.exe (Inno Setup 6)."
}

Push-Location $repoRoot
try {
    & $iscc "/DMyAppVersion=$Version" $issPath
    if ($LASTEXITCODE -ne 0) {
        throw "Falló la compilación de Inno Setup ($LASTEXITCODE)."
    }
} finally {
    Pop-Location
}

$setupPath = Join-Path $repoRoot ("dist\Download-Beta-Rust-Setup-v" + $Version + ".exe")
if (-not (Test-Path $setupPath)) {
    throw "No se generó el instalador esperado: $setupPath"
}
$setupInfo = Get-Item $setupPath
$mb = [math]::Round($setupInfo.Length / 1MB, 2)
Write-Host "INSTALLER_OK=$setupPath" -ForegroundColor Green
Write-Host "INSTALLER_BYTES=$($setupInfo.Length) ($mb MB)" -ForegroundColor Green
