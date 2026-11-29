param(
    [string]$InstallDir = (Split-Path -Parent $PSScriptRoot),
    [string]$ShortcutDir = "",
    [switch]$NoRegistry,
    [switch]$PurgeData
)

$ErrorActionPreference = "Stop"

$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$normalizedPrefix = $InstallDir.TrimEnd("\") + "\"

try {
    $procs = Get-CimInstance Win32_Process -Filter "Name = 'python.exe' OR Name = 'pythonw.exe'" -ErrorAction SilentlyContinue
    foreach ($p in $procs) {
        if ($p.ExecutablePath -and $p.ExecutablePath.StartsWith($normalizedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
        }
    }
} catch {
}

if (-not [string]::IsNullOrWhiteSpace($ShortcutDir)) {
    $testLnk = Join-Path $ShortcutDir "!Download.lnk"
    Remove-Item -LiteralPath $testLnk -Force -ErrorAction SilentlyContinue
} else {
    $startMenuLnk = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\!Download.lnk"
    $desktopDir = [Environment]::GetFolderPath("Desktop")
    if ([string]::IsNullOrWhiteSpace($desktopDir)) {
        $desktopDir = Join-Path $env:USERPROFILE "Desktop"
    }
    $desktopLnk = Join-Path $desktopDir "!Download.lnk"
    Remove-Item -LiteralPath $startMenuLnk -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $desktopLnk -Force -ErrorAction SilentlyContinue
}

if (-not $NoRegistry) {
    $regPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\!Download"
    if (Test-Path $regPath) {
        Remove-Item -Path $regPath -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$escapedDir = $InstallDir.Replace("'", "''")
$cleanupCmd = "Start-Sleep -Seconds 1; Remove-Item -LiteralPath '$escapedDir' -Recurse -Force -ErrorAction SilentlyContinue"
if ($PurgeData -and $env:LOCALAPPDATA) {
    $dataDir = Join-Path $env:LOCALAPPDATA "Juan Corporation\!Download"
    $escapedDataDir = $dataDir.Replace("'", "''")
    $cleanupCmd += "; Remove-Item -LiteralPath '$escapedDataDir' -Recurse -Force -ErrorAction SilentlyContinue"
}

Start-Process -FilePath "powershell.exe" -ArgumentList @("-NoProfile", "-WindowStyle", "Hidden", "-Command", $cleanupCmd) -WindowStyle Hidden
Write-Host "!Download se ha desinstalado correctamente." -ForegroundColor Green
