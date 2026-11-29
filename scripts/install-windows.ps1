param(
    [string]$Version = "latest",
    [string]$LocalZip = "",
    [string]$InstallDir = $(if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA "Juan Corporation\!Download\app" } else { Join-Path $HOME "AppData\Local\Juan Corporation\!Download\app" }),
    [switch]$NoLaunch,
    [switch]$NoDesktopShortcut,
    [string]$ShortcutDir = "",
    [switch]$NoRegistry
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$repo = "juanpqsi279-lgtm/Download"
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)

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
}

Write-Host ""
Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host "  Instalador de !Download para Windows (Juan Corporation)" -ForegroundColor Cyan
Write-Host "  Compatible con Control inteligente de aplicaciones" -ForegroundColor Cyan
Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host ""

$tmpDir = Join-Path $env:TEMP ("exclaim-dl-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    $resolvedVersion = $Version.TrimStart("v")
    if (-not [string]::IsNullOrWhiteSpace($LocalZip)) {
        $zipPath = [System.IO.Path]::GetFullPath($LocalZip)
        if (-not (Test-Path $zipPath)) {
            throw "No se encontró el archivo zip local: $zipPath"
        }
        if ($resolvedVersion -eq "latest") {
            $resolvedVersion = ""
        }
        Write-Host "[1/4] Usando paquete local: $zipPath" -ForegroundColor Yellow
    } else {
        $apiUrl = if ($Version -eq "latest" -or [string]::IsNullOrWhiteSpace($Version)) {
            "https://api.github.com/repos/$repo/releases/latest"
        } else {
            $tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
            "https://api.github.com/repos/$repo/releases/tags/$tag"
        }
        Write-Host "[1/4] Consultando última versión en GitHub Releases..." -ForegroundColor Yellow
        $headers = @{ "User-Agent" = "!Download-Installer/1.0"; "Accept" = "application/vnd.github+json" }
        $release = Invoke-RestMethod -Uri $apiUrl -Headers $headers
        $resolvedVersion = ([string]$release.tag_name).TrimStart("v")

        $winZipAsset = $release.assets | Where-Object {
            $n = ([string]$_.name).ToLowerInvariant()
            $n.EndsWith(".zip") -and ($n -notmatch "linux|macos|darwin")
        } | Select-Object -First 1

        if (-not $winZipAsset -or -not $winZipAsset.browser_download_url) {
            throw "No se encontró el paquete Windows (.zip) en la release $($release.tag_name)."
        }

        $zipPath = Join-Path $tmpDir ([string]$winZipAsset.name)
        Write-Host "[2/4] Descargando $($winZipAsset.name)..." -ForegroundColor Yellow
        Download-File -Url ([string]$winZipAsset.browser_download_url) -DestPath $zipPath
    }

    Write-Host "[3/4] Extrayendo y verificando runtime firmado..." -ForegroundColor Yellow
    $stageDir = Join-Path $tmpDir "staged"
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    Expand-Archive -Path $zipPath -DestinationPath $stageDir -Force

    $entries = @(Get-ChildItem -Path $stageDir)
    $sourceRoot = if ($entries.Count -eq 1 -and $entries[0].PSIsContainer) { $entries[0].FullName } else { $stageDir }

    $stagedPythonw = Join-Path $sourceRoot "runtime\pythonw.exe"
    $stagedDesktop = Join-Path $sourceRoot "desktop_main.py"
    if (-not (Test-Path $stagedPythonw) -or -not (Test-Path $stagedDesktop)) {
        throw "El paquete descargado no contiene un runtime válido de !Download."
    }

    $sig = Get-AuthenticodeSignature -FilePath $stagedPythonw
    if ($sig.Status -ne "Valid" -or ($sig.SignerCertificate.Subject -notmatch "Python Software Foundation")) {
        throw "La firma Authenticode del runtime de Python no es válida ($($sig.Status))."
    }

    Write-Host "[4/4] Instalando en $InstallDir..." -ForegroundColor Yellow
    $normalizedPrefix = $InstallDir.TrimEnd("\") + "\"
    try {
        $procs = Get-CimInstance Win32_Process -Filter "Name = 'python.exe' OR Name = 'pythonw.exe'" -ErrorAction SilentlyContinue
        foreach ($p in $procs) {
            if ($p.ExecutablePath -and $p.ExecutablePath.StartsWith($normalizedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
                Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
            }
        }
        Start-Sleep -Milliseconds 400
    } catch {
    }

    if (-not (Test-Path $InstallDir)) {
        New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    }
    foreach ($subDir in @("app", "runtime", "site-packages", "static", "scripts", "bin")) {
        $existingSub = Join-Path $InstallDir $subDir
        if (Test-Path $existingSub) {
            Remove-Item -Path $existingSub -Recurse -Force
        }
    }
    Copy-Item -Path (Join-Path $sourceRoot "*") -Destination $InstallDir -Recurse -Force

    $shortcutsScript = Join-Path $InstallDir "scripts\install-shortcuts.ps1"
    if (Test-Path $shortcutsScript) {
        $scArgs = @(
            "-NoProfile",
            "-ExecutionPolicy", "Bypass",
            "-File", $shortcutsScript,
            "-InstallDir", $InstallDir
        )
        if (-not [string]::IsNullOrWhiteSpace($resolvedVersion)) {
            $scArgs += @("-Version", $resolvedVersion)
        }
        if ($NoDesktopShortcut) {
            $scArgs += "-NoDesktopShortcut"
        }
        if (-not [string]::IsNullOrWhiteSpace($ShortcutDir)) {
            $scArgs += @("-ShortcutDir", $ShortcutDir)
        }
        if ($NoRegistry) {
            $scArgs += "-NoRegistry"
        }
        & powershell.exe @scArgs
        if ($LASTEXITCODE -ne 0) {
            throw "No se pudieron crear los accesos directos de !Download."
        }
    }

    Write-Host ""
    Write-Host "!Download se instaló correctamente en:" -ForegroundColor Green
    Write-Host "  $InstallDir" -ForegroundColor Gray

    if (-not $NoLaunch) {
        $pythonwExe = Join-Path $InstallDir "runtime\pythonw.exe"
        $desktopPy = Join-Path $InstallDir "desktop_main.py"
        Start-Process -FilePath $pythonwExe -ArgumentList "`"$desktopPy`"" -WorkingDirectory $InstallDir
    }
} finally {
    Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
