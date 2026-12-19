# Puts Sinistar in the Start menu, for this user: a shortcut to
# %USERPROFILE%\.cargo\bin\sinistar.exe with the arcade app icon.
# Rerun after installing a new version if the program has moved.
#   powershell -ExecutionPolicy Bypass -File tools\install_desktop.ps1
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$found = Get-Command sinistar -ErrorAction SilentlyContinue
$bin = if ($found) { $found.Source } else { Join-Path $cargoHome 'bin\sinistar.exe' }
if (-not (Test-Path $bin)) {
    [Console]::Error.WriteLine("sinistar isn't installed yet; run tools\install.ps1 first.")
    exit 1
}

$dataDir = Join-Path $env:APPDATA 'sinistar'
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
$iconDest = Join-Path $dataDir 'icon.ico'
$iconSrc = Join-Path $Root 'packaging\icon.ico'
if (Test-Path $iconSrc) {
    Copy-Item -Force $iconSrc $iconDest
}

$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Sinistar.lnk'
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($link)
$shortcut.TargetPath = $bin
$shortcut.WorkingDirectory = $env:USERPROFILE
if (Test-Path $iconDest) {
    $shortcut.IconLocation = "$iconDest,0"
} else {
    $shortcut.IconLocation = "$bin,0"
}
$shortcut.Description = 'Sinistar (1983 Williams Electronics Arcade) recreated in Rust'
$shortcut.Save()
Write-Host "Sinistar is in the Start menu, running $bin."
