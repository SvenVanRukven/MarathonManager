# Create a MarathonManager shortcut on the current user's desktop.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "marathon-manager.exe"
if (-not (Test-Path $exe)) {
    $release = Join-Path $root "target\release\marathon-manager.exe"
    if (Test-Path $release) { $exe = $release }
}
if (-not (Test-Path $exe)) {
    throw "marathon-manager.exe was not found. Build or extract the Windows app first."
}

$desktop = [Environment]::GetFolderPath("Desktop")
$shortcutPath = Join-Path $desktop "MarathonManager.lnk"
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($shortcutPath)
$shortcut.TargetPath = $exe
$shortcut.WorkingDirectory = Split-Path -Parent $exe
$shortcut.WindowStyle = 1
$shortcut.Description = "MarathonManager race desk"
$shortcut.IconLocation = "$exe,0"
$shortcut.Save()
Write-Output "Desktop shortcut: $shortcutPath"
