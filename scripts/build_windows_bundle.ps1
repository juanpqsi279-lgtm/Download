param(
    [string]$Tag = "v1.7.3",
    [string]$PythonVersion = "3.13.2",
    [string]$OutputDir = "dist",
    [switch]$SkipZip
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$repoRoot = Split-Path -Parent $PSScriptRoot
$outRoot = if ([System.IO.Path]::IsPathRooted($OutputDir)) { $OutputDir } else { Join-Path $repoRoot $OutputDir }
$bundleDir = Join-Path $outRoot "!Download"
$runtimeDir = Join-Path $bundleDir "runtime"
$sitePackagesDir = Join-Path $bundleDir "site-packages"
$binDir = Join-Path $bundleDir "bin"
$scriptsOutDir = Join-Path $bundleDir "scripts"

function Resolve-Uv {
    $cmd = Get-Command uv -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $localUv = Join-Path $env:USERPROFILE ".local\bin\uv.exe"
    if (Test-Path $localUv) { return $localUv }
    $cargoUv = Join-Path $env:USERPROFILE ".cargo\bin\uv.exe"
    if (Test-Path $cargoUv) { return $cargoUv }
    return $null
}

function Download-Archive {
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
}

function Remove-Caches {
    param([Parameter(Mandatory = $true)][string]$RootPath)
    if (-not (Test-Path $RootPath)) { return }
    Get-ChildItem -Path $RootPath -Recurse -Directory -Filter "__pycache__" -ErrorAction SilentlyContinue |
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    Get-ChildItem -Path $RootPath -Recurse -File -Include "*.pyc", "*.pyo" -ErrorAction SilentlyContinue |
        Remove-Item -Force -ErrorAction SilentlyContinue
}

Write-Host "Construyendo paquete Windows compatible con Smart App Control ($Tag)..." -ForegroundColor Cyan

if (Test-Path $bundleDir) {
    Remove-Item -Path $bundleDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $bundleDir, $runtimeDir, $sitePackagesDir, $binDir, $scriptsOutDir | Out-Null

$tmpDir = Join-Path $env:TEMP ("exclaim-win-bundle-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    # 1. Official PSF-signed Python embeddable runtime
    $pyUrl = "https://www.python.org/ftp/python/$PythonVersion/python-$PythonVersion-embed-amd64.zip"
    $pyZip = Join-Path $tmpDir "python-embed.zip"
    Write-Host "[1/5] Descargando runtime oficial firmado Python $PythonVersion..." -ForegroundColor Yellow
    Download-Archive -Url $pyUrl -DestPath $pyZip
    Expand-Archive -Path $pyZip -DestinationPath $runtimeDir -Force

    foreach ($signedFile in @("python.exe", "pythonw.exe", "python313.dll")) {
        $targetFile = Join-Path $runtimeDir $signedFile
        if (-not (Test-Path $targetFile)) {
            throw "Falta $signedFile dentro del paquete embeddable de Python."
        }
        $sig = Get-AuthenticodeSignature -FilePath $targetFile
        if ($sig.Status -ne "Valid" -or ($sig.SignerCertificate.Subject -notmatch "Python Software Foundation")) {
            throw "La firma Authenticode de $signedFile no es válida ($($sig.Status))."
        }
    }

    $pthFile = Get-ChildItem -Path $runtimeDir -Filter "python*._pth" | Select-Object -First 1
    if (-not $pthFile) {
        $pthPath = Join-Path $runtimeDir "python313._pth"
    } else {
        $pthPath = $pthFile.FullName
    }
    $pthLines = @(
        "python313.zip",
        ".",
        "..",
        "..\site-packages",
        "import site"
    )
    [System.IO.File]::WriteAllLines($pthPath, $pthLines, (New-Object System.Text.ASCIIEncoding))

    # 2. Install Python dependencies into site-packages (without pip console .exe shims)
    $uvExe = Resolve-Uv
    if (-not $uvExe) {
        Write-Host "[2/5] Instalando uv..." -ForegroundColor Yellow
        Invoke-Expression ((Invoke-WebRequest -Uri "https://astral.sh/uv/install.ps1" -UseBasicParsing).Content)
        $uvExe = Resolve-Uv
        if (-not $uvExe) {
            throw "No se pudo encontrar uv después de instalarlo."
        }
    }

    Write-Host "[2/5] Instalando dependencias en site-packages..." -ForegroundColor Yellow
    $runtimePy = Join-Path $runtimeDir "python.exe"
    $prevVenv = $env:VIRTUAL_ENV
    $env:VIRTUAL_ENV = $null
    try {
        & $uvExe pip install --python $runtimePy --target $sitePackagesDir -r (Join-Path $repoRoot "pyproject.toml")
        if ($LASTEXITCODE -ne 0) {
            throw "Falló la instalación de dependencias con uv pip install."
        }
    } finally {
        $env:VIRTUAL_ENV = $prevVenv
    }

    $shimBin = Join-Path $sitePackagesDir "bin"
    if (Test-Path $shimBin) {
        Remove-Item -Path $shimBin -Recurse -Force
    }
    Remove-Caches -RootPath $sitePackagesDir

    # 3. Copy or download portable binaries (ffmpeg, ffprobe, deno)
    Write-Host "[3/5] Preparando FFmpeg, FFprobe y Deno portables..." -ForegroundColor Yellow
    $repoBin = Join-Path $repoRoot "bin"
    $repoFfmpeg = Join-Path $repoBin "ffmpeg.exe"
    $repoFfprobe = Join-Path $repoBin "ffprobe.exe"
    $repoDeno = Join-Path $repoBin "deno.exe"

    if ((Test-Path $repoFfmpeg) -and (Test-Path $repoFfprobe)) {
        Copy-Item -Path $repoFfmpeg -Destination (Join-Path $binDir "ffmpeg.exe") -Force
        Copy-Item -Path $repoFfprobe -Destination (Join-Path $binDir "ffprobe.exe") -Force
    } else {
        $ffmpegZip = Join-Path $tmpDir "ffmpeg.zip"
        Download-Archive -Url "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip" -DestPath $ffmpegZip
        $ffmpegExtract = Join-Path $tmpDir "ffmpeg"
        Expand-Archive -Path $ffmpegZip -DestinationPath $ffmpegExtract -Force
        $foundFfmpeg = Get-ChildItem -Path $ffmpegExtract -Recurse -Filter "ffmpeg.exe" | Select-Object -First 1
        $foundFfprobe = Get-ChildItem -Path $ffmpegExtract -Recurse -Filter "ffprobe.exe" | Select-Object -First 1
        if (-not $foundFfmpeg -or -not $foundFfprobe) {
            throw "No se encontraron ffmpeg.exe o ffprobe.exe."
        }
        Copy-Item -Path $foundFfmpeg.FullName -Destination (Join-Path $binDir "ffmpeg.exe") -Force
        Copy-Item -Path $foundFfprobe.FullName -Destination (Join-Path $binDir "ffprobe.exe") -Force
    }

    if (Test-Path $repoDeno) {
        Copy-Item -Path $repoDeno -Destination (Join-Path $binDir "deno.exe") -Force
    } else {
        $denoZip = Join-Path $tmpDir "deno.zip"
        Download-Archive -Url "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip" -DestPath $denoZip
        $denoExtract = Join-Path $tmpDir "deno"
        Expand-Archive -Path $denoZip -DestinationPath $denoExtract -Force
        $foundDeno = Get-ChildItem -Path $denoExtract -Recurse -Filter "deno.exe" | Select-Object -First 1
        if (-not $foundDeno) {
            throw "No se encontró deno.exe."
        }
        Copy-Item -Path $foundDeno.FullName -Destination (Join-Path $binDir "deno.exe") -Force
    }

    $denoSig = Get-AuthenticodeSignature -FilePath (Join-Path $binDir "deno.exe")
    if ($denoSig.Status -ne "Valid") {
        throw "La firma Authenticode de deno.exe no es válida ($($denoSig.Status))."
    }

    # 4. Copy application sources and launcher helpers
    Write-Host "[4/5] Copiando aplicación, recursos y scripts de instalación..." -ForegroundColor Yellow
    Copy-Item -Path (Join-Path $repoRoot "app") -Destination (Join-Path $bundleDir "app") -Recurse -Force
    Remove-Caches -RootPath (Join-Path $bundleDir "app")
    Copy-Item -Path (Join-Path $repoRoot "static") -Destination (Join-Path $bundleDir "static") -Recurse -Force
    Copy-Item -Path (Join-Path $repoRoot "desktop_main.py") -Destination (Join-Path $bundleDir "desktop_main.py") -Force
    Copy-Item -Path (Join-Path $repoRoot "pyproject.toml") -Destination (Join-Path $bundleDir "pyproject.toml") -Force
    Copy-Item -Path (Join-Path $repoRoot "LICENSE") -Destination (Join-Path $bundleDir "LICENSE") -Force
    Copy-Item -Path (Join-Path $repoRoot "README.md") -Destination (Join-Path $bundleDir "README.md") -Force
    Copy-Item -Path (Join-Path $repoRoot "scripts\install-shortcuts.ps1") -Destination (Join-Path $scriptsOutDir "install-shortcuts.ps1") -Force
    Copy-Item -Path (Join-Path $repoRoot "scripts\uninstall-windows.ps1") -Destination (Join-Path $scriptsOutDir "uninstall-windows.ps1") -Force

    $batContent = @(
        "@echo off",
        "setlocal",
        'start "" "%~dp0runtime\pythonw.exe" "%~dp0desktop_main.py"'
    ) -join "`r`n"
    [System.IO.File]::WriteAllText((Join-Path $bundleDir "Abrir !Download.bat"), $batContent + "`r`n", (New-Object System.Text.ASCIIEncoding))

    $readmeTxt = @"
!Download $Tag - Juan Corporation
==================================================

Compatible con Windows 10/11 y Control inteligente de aplicaciones (Smart App Control):
usa el runtime oficial de Python firmado por Python Software Foundation (sin ejecutables sin firmar).

USO PORTABLE:
  Haz doble clic en: Abrir !Download.bat

INSTALACION CON ACCESOS DIRECTOS Y AUTO-ACTUALIZACION:
  Abre PowerShell y ejecuta:
    irm https://raw.githubusercontent.com/juanpqsi279-lgtm/Download/main/scripts/install-windows.ps1 | iex
"@
    [System.IO.File]::WriteAllText((Join-Path $bundleDir "LEEME-WINDOWS.txt"), $readmeTxt, [System.Text.Encoding]::UTF8)

    # 5. Verify bundle self-check & imports
    Write-Host "[5/5] Verificando ejecución y dependencias dentro del runtime firmado..." -ForegroundColor Yellow
    & $runtimePy (Join-Path $bundleDir "desktop_main.py") --self-check
    if ($LASTEXITCODE -ne 0) {
        throw "Falló --self-check en el paquete Windows."
    }
    & $runtimePy -c "import webview, clr, fastapi, uvicorn, yt_dlp, httpx; from webview.platforms import edgechromium; print('BUNDLE IMPORTS OK')"
    if ($LASTEXITCODE -ne 0) {
        throw "Falló la verificación de imports en el paquete Windows."
    }

    Remove-Caches -RootPath (Join-Path $bundleDir "app")
    Remove-Caches -RootPath $sitePackagesDir

    if (-not $SkipZip) {
        $zipPath = Join-Path $outRoot "Download-Portable-$Tag.zip"
        if (Test-Path $zipPath) {
            Remove-Item -Path $zipPath -Force
        }
        Compress-Archive -Path $bundleDir -DestinationPath $zipPath -Force
        Write-Host "Paquete generado: $zipPath" -ForegroundColor Green
    }
} finally {
    Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
