param(
    [string]$InstallDir = (Split-Path -Parent $PSScriptRoot),
    [string]$Version = "",
    [switch]$NoDesktopShortcut,
    [string]$ShortcutDir = "",
    [switch]$NoRegistry
)

$ErrorActionPreference = "Stop"

$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$pythonwExe = Join-Path $InstallDir "runtime\pythonw.exe"
$desktopPy = Join-Path $InstallDir "desktop_main.py"
$iconIco = Join-Path $InstallDir "static\icon.ico"
$uninstallScript = Join-Path $InstallDir "scripts\uninstall-windows.ps1"

if (-not (Test-Path $pythonwExe)) {
    throw "No se encontró runtime\pythonw.exe en: $InstallDir"
}
if (-not (Test-Path $desktopPy)) {
    throw "No se encontró desktop_main.py en: $InstallDir"
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    $configPy = Join-Path $InstallDir "app\config.py"
    if (Test-Path $configPy) {
        $cfgText = Get-Content -Path $configPy -Raw -Encoding UTF8
        if ($cfgText -match 'APP_VERSION\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        }
    }
    if ([string]::IsNullOrWhiteSpace($Version)) {
        $Version = "1.7.3"
    }
}
$Version = $Version.TrimStart("v")

$shell = New-Object -ComObject WScript.Shell

function New-AppShortcut {
    param(
        [Parameter(Mandatory = $true)][string]$Path
    )
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path $parent)) {
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
    }
    $sc = $shell.CreateShortcut($Path)
    $sc.TargetPath = $pythonwExe
    $sc.Arguments = "`"$desktopPy`""
    $sc.WorkingDirectory = $InstallDir
    $sc.Description = "!Download ($Version) - Juan Corporation"
    if (Test-Path $iconIco) {
        $sc.IconLocation = "$iconIco,0"
    }
    $sc.Save()
}

if (-not [string]::IsNullOrWhiteSpace($ShortcutDir)) {
    New-AppShortcut -Path (Join-Path $ShortcutDir "!Download.lnk")
} else {
    $startMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
    New-AppShortcut -Path (Join-Path $startMenuDir "!Download.lnk")

    if (-not $NoDesktopShortcut) {
        $desktopDir = [Environment]::GetFolderPath("Desktop")
        if ([string]::IsNullOrWhiteSpace($desktopDir)) {
            $desktopDir = Join-Path $env:USERPROFILE "Desktop"
        }
        New-AppShortcut -Path (Join-Path $desktopDir "!Download.lnk")
    }
}

if (-not $NoRegistry) {
    $regPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\!Download"
    if (-not (Test-Path $regPath)) {
        New-Item -Path $regPath -Force | Out-Null
    }
    New-ItemProperty -Path $regPath -Name "DisplayName" -Value "!Download" -PropertyType String -Force | Out-Null
    New-ItemProperty -Path $regPath -Name "DisplayVersion" -Value $Version -PropertyType String -Force | Out-Null
    New-ItemProperty -Path $regPath -Name "Publisher" -Value "Juan Corporation" -PropertyType String -Force | Out-Null
    New-ItemProperty -Path $regPath -Name "InstallLocation" -Value $InstallDir -PropertyType String -Force | Out-Null
    if (Test-Path $iconIco) {
        New-ItemProperty -Path $regPath -Name "DisplayIcon" -Value $iconIco -PropertyType String -Force | Out-Null
    }
    $uninstallCmd = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$uninstallScript`""
    New-ItemProperty -Path $regPath -Name "UninstallString" -Value $uninstallCmd -PropertyType String -Force | Out-Null
    New-ItemProperty -Path $regPath -Name "NoModify" -Value 1 -PropertyType DWord -Force | Out-Null
    New-ItemProperty -Path $regPath -Name "NoRepair" -Value 1 -PropertyType DWord -Force | Out-Null
}

Write-Host "Accesos directos y registro configurados para !Download v$Version." -ForegroundColor Green
