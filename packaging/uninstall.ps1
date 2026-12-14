# Removes Sticky Reminders. Your reminders file in %APPDATA%\Sticky Reminders is kept.
$name = 'Sticky Reminders'
$dest = Join-Path $env:LOCALAPPDATA "Programs\$name"
Get-Process -Name $name -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 800
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
foreach ($v in @('com.stickyreminders.app', $name, 'electron.app.Sticky Reminders')) { Remove-ItemProperty -Path $run -Name $v -ErrorAction SilentlyContinue }
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\StickyReminders' -Recurse -ErrorAction SilentlyContinue
foreach ($dir in @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop'))) { Remove-Item (Join-Path $dir "$name.lnk") -ErrorAction SilentlyContinue }
Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$name removed. Your reminders are still in $env:APPDATA\$name if you reinstall."
Write-Host "If you connected Claude Desktop, remove 'sticky-reminders' from its settings (Settings > Developer)."
