param(
    [string]$Version = "latest",
    [string]$LocalInstaller = "",
    [switch]$NoLaunch
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$repo = "juanpqsi279-lgtm/Download"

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
Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host ""

$tmpDir = Join-Path $env:TEMP ("exclaim-dl-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    if (-not [string]::IsNullOrWhiteSpace($LocalInstaller)) {
        $exePath = [System.IO.Path]::GetFullPath($LocalInstaller)
        if (-not (Test-Path $exePath)) {
            throw "No se encontró el instalador local: $exePath"
        }
        Write-Host "[1/2] Usando instalador local: $exePath" -ForegroundColor Yellow
    } else {
        $apiUrl = if ($Version -eq "latest" -or [string]::IsNullOrWhiteSpace($Version)) {
            "https://api.github.com/repos/$repo/releases/latest"
        } else {
            $tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
            "https://api.github.com/repos/$repo/releases/tags/$tag"
        }
        Write-Host "[1/2] Consultando versión en GitHub Releases..." -ForegroundColor Yellow
        $headers = @{ "User-Agent" = "!Download-Installer/1.0"; "Accept" = "application/vnd.github+json" }
        $release = Invoke-RestMethod -Uri $apiUrl -Headers $headers

        $setupAsset = $release.assets | Where-Object {
            $n = ([string]$_.name).ToLowerInvariant()
            $n.EndsWith(".exe") -and ($n -match "setup")
        } | Select-Object -First 1

        if (-not $setupAsset) {
            $setupAsset = $release.assets | Where-Object {
                ([string]$_.name).ToLowerInvariant().EndsWith(".exe")
            } | Select-Object -First 1
        }

        if (-not $setupAsset -or -not $setupAsset.browser_download_url) {
            throw "No se encontró el instalador .exe en la release $($release.tag_name)."
        }

        $exePath = Join-Path $tmpDir ([string]$setupAsset.name)
        Write-Host "[1/2] Descargando $($setupAsset.name)..." -ForegroundColor Yellow
        Download-File -Url ([string]$setupAsset.browser_download_url) -DestPath $exePath
    }

    Write-Host "[2/2] Ejecutando instalación silenciosa..." -ForegroundColor Yellow
    $setupArgs = @("/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS")
    if ($NoLaunch) {
        $setupArgs += "/NORELAUNCH"
    }
    $proc = Start-Process -FilePath $exePath -ArgumentList $setupArgs -Wait -PassThru
    if ($proc.ExitCode -ne 0) {
        throw "El instalador terminó con código $($proc.ExitCode)."
    }

    Write-Host ""
    Write-Host "!Download se instaló correctamente." -ForegroundColor Green
} finally {
    Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
