# Installs Sticky Reminders for the current user (no admin needed).
$ErrorActionPreference = 'Stop'
$name = 'Sticky Reminders'
$src  = Join-Path $PSScriptRoot 'app'
$dest = Join-Path $env:LOCALAPPDATA "Programs\$name"
$exe  = Join-Path $dest "$name.exe"

Write-Host "Installing $name to $dest ..."
Get-Process -Name $name -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 800
if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item -Path (Join-Path $src '*') -Destination $dest -Recurse -Force
Copy-Item -Path (Join-Path $PSScriptRoot 'uninstall.ps1'), (Join-Path $PSScriptRoot 'Uninstall.cmd') -Destination $dest -Force
Get-ChildItem $dest -Recurse | Unblock-File

$shell = New-Object -ComObject WScript.Shell
foreach ($dir in @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop'))) {
  $lnk = $shell.CreateShortcut((Join-Path $dir "$name.lnk"))
  $lnk.TargetPath = $exe; $lnk.WorkingDirectory = $dest; $lnk.IconLocation = "$exe,0"
  $lnk.Description = 'Hourly sticky-note reminders'
  $lnk.Save()
}

# Shows in Settings > Apps so it can be removed like any other app.
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\StickyReminders'
New-Item -Path $key -Force | Out-Null
Set-ItemProperty $key DisplayName $name
Set-ItemProperty $key DisplayVersion '1.0.0'
Set-ItemProperty $key Publisher $name
Set-ItemProperty $key DisplayIcon "$exe,0"
Set-ItemProperty $key InstallLocation $dest
Set-ItemProperty $key UninstallString ('"' + (Join-Path $dest 'Uninstall.cmd') + '"')
Set-ItemProperty $key NoModify 1 -Type DWord
Set-ItemProperty $key NoRepair 1 -Type DWord

Start-Process -FilePath $exe
Write-Host "Done. $name is running (bottom-right of your main screen) and will start with Windows."
