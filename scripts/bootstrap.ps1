$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$root = Split-Path -Parent $PSScriptRoot
$pythonVersion = "3.13.2"
$runtimeDir = Join-Path $root "runtime"
$runtimePy = Join-Path $runtimeDir "python.exe"
$runtimePyw = Join-Path $runtimeDir "pythonw.exe"
$sitePackagesDir = Join-Path $root "site-packages"
$fastapiMarker = Join-Path $sitePackagesDir "fastapi"
$binDir = Join-Path $root "bin"
$ffmpegExe = Join-Path $binDir "ffmpeg.exe"
$ffprobeExe = Join-Path $binDir "ffprobe.exe"
$denoExe = Join-Path $binDir "deno.exe"

if (
    (Test-Path $runtimePy) -and
    (Test-Path $runtimePyw) -and
    (Test-Path $fastapiMarker) -and
    (Test-Path $ffmpegExe) -and
    (Test-Path $ffprobeExe) -and
    (Test-Path $denoExe)
) {
    Write-Host "Entorno de !Download listo." -ForegroundColor Green
    exit 0
}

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

Write-Host ""
Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host "  Configurando !Download por primera vez (Juan Corporation)" -ForegroundColor Cyan
Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host ""

Set-Location $root

if (-not (Test-Path $runtimePy) -or -not (Test-Path $runtimePyw)) {
    Write-Host "[1/3] Descargando runtime oficial firmado Python $pythonVersion..." -ForegroundColor Yellow
    New-Item -ItemType Directory -Force -Path $runtimeDir | Out-Null
    $pyTmp = Join-Path $env:TEMP ("exclaim-py-embed-" + [guid]::NewGuid().ToString("N") + ".zip")
    try {
        Download-Archive -Url "https://www.python.org/ftp/python/$pythonVersion/python-$pythonVersion-embed-amd64.zip" -DestPath $pyTmp
        Expand-Archive -Path $pyTmp -DestinationPath $runtimeDir -Force
    } finally {
        Remove-Item -Path $pyTmp -Force -ErrorAction SilentlyContinue
    }

    foreach ($signedFile in @("python.exe", "pythonw.exe", "python313.dll")) {
        $targetFile = Join-Path $runtimeDir $signedFile
        $sig = Get-AuthenticodeSignature -FilePath $targetFile
        if ($sig.Status -ne "Valid" -or ($sig.SignerCertificate.Subject -notmatch "Python Software Foundation")) {
            throw "La firma Authenticode de $signedFile no es válida ($($sig.Status))."
        }
    }

    $pthFile = Get-ChildItem -Path $runtimeDir -Filter "python*._pth" | Select-Object -First 1
    $pthPath = if ($pthFile) { $pthFile.FullName } else { Join-Path $runtimeDir "python313._pth" }
    $pthLines = @(
        "python313.zip",
        ".",
        "..",
        "..\site-packages",
        "import site"
    )
    [System.IO.File]::WriteAllLines($pthPath, $pthLines, (New-Object System.Text.ASCIIEncoding))
}

if (-not (Test-Path $fastapiMarker)) {
    $uvExe = Resolve-Uv
    if (-not $uvExe) {
        Write-Host "[2/3] Instalando uv (gestor de paquetes)..." -ForegroundColor Yellow
        Invoke-Expression ((Invoke-WebRequest -Uri "https://astral.sh/uv/install.ps1" -UseBasicParsing).Content)
        $uvExe = Resolve-Uv
        if (-not $uvExe) {
            throw "No se pudo encontrar uv después de instalarlo."
        }
    }

    Write-Host "[2/3] Instalando dependencias de !Download en site-packages..." -ForegroundColor Yellow
    New-Item -ItemType Directory -Force -Path $sitePackagesDir | Out-Null
    $prevVenv = $env:VIRTUAL_ENV
    $env:VIRTUAL_ENV = $null
    try {
        & $uvExe pip install --python $runtimePy --target $sitePackagesDir -r (Join-Path $root "pyproject.toml")
        if ($LASTEXITCODE -ne 0) { throw "Falló la instalación de dependencias." }
    } finally {
        $env:VIRTUAL_ENV = $prevVenv
    }

    $shimBin = Join-Path $sitePackagesDir "bin"
    if (Test-Path $shimBin) {
        Remove-Item -Path $shimBin -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$needFfmpeg = (-not (Test-Path $ffmpegExe)) -or (-not (Test-Path $ffprobeExe))
$needDeno = -not (Test-Path $denoExe)

if ($needFfmpeg -or $needDeno) {
    New-Item -ItemType Directory -Force -Path $binDir | Out-Null
    $tmpDir = Join-Path $env:TEMP ("exclaim-dl-setup-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

    try {
        if ($needFfmpeg) {
            Write-Host "[3/3] Descargando FFmpeg y FFprobe portables..." -ForegroundColor Yellow
            $ffmpegZip = Join-Path $tmpDir "ffmpeg.zip"
            Download-Archive -Url "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip" -DestPath $ffmpegZip
            $ffmpegExtract = Join-Path $tmpDir "ffmpeg"
            Expand-Archive -Path $ffmpegZip -DestinationPath $ffmpegExtract -Force
            $foundFfmpeg = Get-ChildItem -Path $ffmpegExtract -Recurse -Filter "ffmpeg.exe" | Select-Object -First 1
            $foundFfprobe = Get-ChildItem -Path $ffmpegExtract -Recurse -Filter "ffprobe.exe" | Select-Object -First 1
            if (-not $foundFfmpeg -or -not $foundFfprobe) {
                throw "No se encontraron ffmpeg.exe o ffprobe.exe dentro del archivo descargado."
            }
            Copy-Item -Path $foundFfmpeg.FullName -Destination $ffmpegExe -Force
            Copy-Item -Path $foundFfprobe.FullName -Destination $ffprobeExe -Force
        }

        if ($needDeno) {
            Write-Host "[3/3] Descargando Deno portable..." -ForegroundColor Yellow
            $denoZip = Join-Path $tmpDir "deno.zip"
            Download-Archive -Url "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip" -DestPath $denoZip
            $denoExtract = Join-Path $tmpDir "deno"
            Expand-Archive -Path $denoZip -DestinationPath $denoExtract -Force
            $foundDeno = Get-ChildItem -Path $denoExtract -Recurse -Filter "deno.exe" | Select-Object -First 1
            if (-not $foundDeno) {
                throw "No se encontró deno.exe dentro del archivo descargado."
            }
            Copy-Item -Path $foundDeno.FullName -Destination $denoExe -Force
        }
    } finally {
        Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ""
Write-Host "!Download quedó configurado correctamente (runtime firmado PSF)." -ForegroundColor Green
exit 0
