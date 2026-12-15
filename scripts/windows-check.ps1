# Checks a freshly built installer on a real Windows machine (used by CI):
#   - installs version 1.0.2, then runs the new installer exactly as 1.0.2's
#     updater would, and checks the move: old program gone, reminders intact,
#     new app running, Claude still connected
#   - talks to the installed exe's Claude (MCP) server over stdin/stdout
#   - measures both versions: size, time to window, memory, idle CPU
#   - checks an update over itself and the uninstaller
# Writes a plain-text report; exits 1 if any check failed.
param(
  [Parameter(Mandatory)][string]$Installer,
  [string]$OldInstaller = '',
  [string]$Report = 'windows-check.txt'
)
$ErrorActionPreference = 'Stop'
$failed = 0
$lines = [System.Collections.Generic.List[string]]::new()
$Report = [System.IO.Path]::GetFullPath($Report)
Set-Content -Path $Report -Value '' -NoNewline
# Every line goes to the report file straight away, so a run that is cut short still leaves its findings.
function Say([string]$m) { Write-Host $m; $lines.Add($m); Add-Content -Path $Report -Value $m }
# Run a program and wait for it alone (Start-Process -Wait would also wait for anything it starts, such as the app).
function Run([string]$exe, [string[]]$arguments, [int]$timeoutSec = 300) {
  $p = Start-Process $exe -ArgumentList $arguments -PassThru
  if (-not $p.WaitForExit($timeoutSec * 1000)) { try { $p.Kill() } catch {}; throw "$(Split-Path $exe -Leaf) did not finish within $timeoutSec s" }
  $p.ExitCode
}
function Check($ok, [string]$what) { if ($ok) { Say "ok    $what" } else { Say "FAIL  $what"; $script:failed++ } }
function Soft($ok, [string]$what) { if ($ok) { Say "ok    $what" } else { Say "note  NOT: $what" } }
function Stage([string]$name, [scriptblock]$body) {
  Say ""; Say "== $name"
  try { & $body } catch { Say "FAIL  $name stopped: $($_.Exception.Message) @ $($_.InvocationInfo.ScriptLineNumber)"; $script:failed++ }
}
function MB($bytes) { '{0:N1} MB' -f ($bytes / 1MB) }

$data    = Join-Path $env:APPDATA 'Sticky Reminders'
$file    = Join-Path $data 'reminders.json'
$newDir  = Join-Path $env:LOCALAPPDATA 'Sticky Reminders'
$newExe  = Join-Path $newDir 'sticky-reminders.exe'
$oldDir  = Join-Path $env:LOCALAPPDATA 'Programs\sticky-reminders'
$oldExe  = Join-Path $oldDir 'Sticky Reminders.exe'
$guid    = 'a4479f0c-b92e-5e98-b77e-2672ec02333d'
$uninst  = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$runKey  = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$claude  = Join-Path $env:APPDATA 'Claude\claude_desktop_config.json'

Add-Type -Namespace Win -Name User32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);'

function Tree([int]$root) {
  $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId
  $ids = [System.Collections.Generic.List[int]]::new(); $ids.Add($root)
  for ($i = 0; $i -lt $ids.Count; $i++) { foreach ($p in $all) { if ($p.ParentProcessId -eq $ids[$i] -and -not $ids.Contains([int]$p.ProcessId)) { $ids.Add([int]$p.ProcessId) } } }
  $ids
}
# Memory as Task Manager shows it (private working set), plus working set and CPU time, for a process and its children.
function Usage([int]$root) {
  $ids = Tree $root
  $ps = @(Get-Process -Id $ids -ErrorAction SilentlyContinue)
  $private = 0
  try { $private = (Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess, WorkingSetPrivate | Where-Object { $ids -contains [int]$_.IDProcess } | Measure-Object WorkingSetPrivate -Sum).Sum } catch {}
  [pscustomobject]@{
    n = $ps.Count; names = (($ps | Group-Object Name | ForEach-Object { "$($_.Count)x $($_.Name)" }) -join ', ')
    private = $private; ws = ($ps | Measure-Object WorkingSet64 -Sum).Sum
    cpu = ($ps | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  }
}
function WaitWindow([System.Diagnostics.Process]$p, [int]$timeoutMs = 40000) {
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
    $p.Refresh(); if ($p.HasExited) { return -1 }
    if ($p.MainWindowHandle -ne [IntPtr]::Zero) { return $sw.ElapsedMilliseconds }
    Start-Sleep -Milliseconds 5
  }
  -1
}
function StopAll([string]$name) {
  Get-Process -Name $name -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  for ($i = 0; $i -lt 50 -and (Get-Process -Name $name -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 100 }
  Start-Sleep -Milliseconds 1500
}
function DirSize([string]$dir) { (Get-ChildItem $dir -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum }
# Start the app a few times and time how long its window takes to appear; leave the last one running.
function Measure-App([string]$label, [string]$exe, [string]$procName) {
  $times = @(); $p = $null
  for ($i = 0; $i -lt 6; $i++) {
    StopAll $procName
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = [System.Diagnostics.Process]::Start($exe)
    $w = WaitWindow $p
    if ($w -lt 0) { Say "note  ${label}: no window appeared on run $i"; continue }
    $times += [int]$sw.ElapsedMilliseconds
  }
  if (-not $times.Count) { Say "note  ${label}: could not time start-up"; return $null }
  $warm = @($times | Select-Object -Skip 1 | Sort-Object)
  $median = if ($warm.Count) { $warm[[int][math]::Floor(($warm.Count - 1) / 2)] } else { $times[0] }
  Say "$label start to window: first $($times[0]) ms, then $($warm -join ', ') ms (median $median ms)"
  Start-Sleep -Seconds 25
  $a = Usage $p.Id
  Start-Sleep -Seconds 60
  $b = Usage $p.Id
  Say "$label idle, window showing: $($a.n) processes ($($a.names)); memory $(MB $a.private) private working set, $(MB $a.ws) working set"
  Say ("$label idle CPU: {0:N0} ms of CPU in 60 s ({1:N2}% of one core)" -f ($b.cpu - $a.cpu), (($b.cpu - $a.cpu) / 600))
  $p
}
function Tasks { (Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json).tasks }

$wv = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv
$os = (Get-CimInstance Win32_OperatingSystem)
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1)
Say "Machine: $($os.Caption) $($os.Version), $($cpu.Name.Trim()), $($cpu.NumberOfLogicalProcessors) logical processors, $([math]::Round($os.TotalVisibleMemorySize / 1MB, 1)) GB RAM, WebView2 runtime $wv"
Say "New installer: $(MB (Get-Item $Installer).Length) ($((Get-Item $Installer).Length) bytes)"

Stage 'Reminders as version 1.0.2 left them' {
  New-Item -ItemType Directory -Force -Path (Join-Path $data 'inbox') | Out-Null
  $seed = [ordered]@{
    version = 1
    tasks = @(
      [ordered]@{ id = '3fa9c1d2'; title = 'Call the bank'; note = 'Today 3pm'; urgent = $true; source = 'claude'; color = 2; created = 1797246000000; done = $false; snoozeUntil = $null },
      [ordered]@{ id = 'aa11bb22'; title = "Book MOT `u{2014} caf`u{e9}"; note = ''; urgent = $false; source = 'me'; color = 0; created = 1797246000001; done = $true; snoozeUntil = $null; doneAt = 1797249600000 },
      [ordered]@{ id = 'cc33dd44'; title = 'Back in 2040'; note = ''; urgent = $false; source = 'me'; color = 3; created = 1797246000002; done = $false; snoozeUntil = 2208988800000 }
    )
    prefs = [ordered]@{ mode = 'corner'; nudges = $false; interval = 60; dailyTime = '09:00'; weekends = $false; startHour = 8; endHour = 17; sound = $false; onTop = $false; snap = $true; welcomed = $true }
  }
  [System.IO.File]::WriteAllText($file, ($seed | ConvertTo-Json -Depth 6), [System.Text.UTF8Encoding]::new($false))
  Say "seeded $file with $((Tasks).Count) reminders"
}

if ($OldInstaller) {
  Stage 'Version 1.0.2 (Electron), installed from its release' {
    Say "1.0.2 installer: $(MB (Get-Item $OldInstaller).Length)"
    $code = Run $OldInstaller @('/S')
    Say "1.0.2 installer exit code $code"
    for ($i = 0; $i -lt 60 -and -not (Test-Path $oldExe); $i++) { Start-Sleep -Milliseconds 500 }
    Check (Test-Path $oldExe) "1.0.2 installed to $oldDir"
    Check (Test-Path "$uninst\$guid") '1.0.2 uninstall entry is where the new installer expects it'
    Say "1.0.2 installed size: $(MB (DirSize $oldDir))"
    $script:oldProc = Measure-App '1.0.2' $oldExe 'Sticky Reminders'
    $run = Get-ItemProperty $runKey -ErrorAction SilentlyContinue
    $names = @($run.PSObject.Properties | Where-Object { $_.Value -like '*Sticky Reminders.exe*' } | ForEach-Object { $_.Name })
    Say "1.0.2 start-with-Windows entries: $($names -join ', ')"
    Check ((Tasks).Count -eq 3) '1.0.2 kept the three reminders'
    # Connected to Claude Desktop the way 1.0.2's tray menu does it.
    New-Item -ItemType Directory -Force -Path (Split-Path $claude) | Out-Null
    $cfg = [ordered]@{ theme = 'dark'; mcpServers = [ordered]@{
      other = [ordered]@{ command = 'npx'; args = @('-y', 'something') }
      'sticky-reminders' = [ordered]@{ command = $oldExe; args = @((Join-Path $oldDir 'resources\mcp\mcp-server.js')); env = [ordered]@{ ELECTRON_RUN_AS_NODE = '1' } } } }
    [System.IO.File]::WriteAllText($claude, ($cfg | ConvertTo-Json -Depth 6), [System.Text.UTF8Encoding]::new($false))
    Check (Test-Path (Join-Path $data 'Local Storage')) '1.0.2 left browser data in the data folder (to be cleaned up)'
    Say "data folder with 1.0.2's browser caches: $(MB (DirSize $data))"
  }
}

Stage 'Update the way 1.0.2 does it: Setup.exe --updated /S --force-run (old app still running)' {
  $before = Tasks | ConvertTo-Json -Depth 6 -Compress
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $code = Run $Installer @('--updated', '/S', '--force-run')
  Say "installer finished in $([int]$sw.Elapsed.TotalSeconds) s with exit code $code"
  Check ($code -eq 0) 'installer succeeded'
  Check (Test-Path $newExe) "new app installed to $newDir"
  $p = $null
  for ($n = 0; $n -lt 100 -and -not $p; $n++) { $p = Get-Process -Name 'sticky-reminders' -ErrorAction SilentlyContinue | Select-Object -First 1; if (-not $p) { Start-Sleep -Milliseconds 200 } }
  Check ($null -ne $p) 'new app was started by the installer (--force-run)'
  if ($p) { Check ((WaitWindow $p) -ge 0) 'new app put its window on screen' }
  if ($OldInstaller) {
    Check (-not (Get-Process -Name 'Sticky Reminders' -ErrorAction SilentlyContinue)) 'old app is no longer running'
    Check (-not (Test-Path $oldExe)) 'old program folder removed'
    Check (-not (Test-Path "$uninst\$guid")) 'old uninstall entry removed'
    Check (-not (Test-Path "HKCU:\Software\$guid")) 'old installer registry key removed'
  }
  Check (Test-Path "$uninst\Sticky Reminders") 'new uninstall entry present'
  Say "new version in Apps list: $((Get-ItemProperty "$uninst\Sticky Reminders").DisplayVersion)"
  Start-Sleep -Seconds 4
  Check ((Tasks | ConvertTo-Json -Depth 6 -Compress) -eq $before) 'reminders.json: every reminder exactly as before'
  Check (Test-Path (Join-Path $data 'reminders.before-v2.json')) 'a copy of the 1.x reminders file was kept'
  $sh = New-Object -ComObject WScript.Shell
  foreach ($lnk in @((Join-Path ([Environment]::GetFolderPath('Desktop')) 'Sticky Reminders.lnk'), (Join-Path ([Environment]::GetFolderPath('Programs')) 'Sticky Reminders.lnk'))) {
    Check ((Test-Path $lnk) -and ($sh.CreateShortcut($lnk).TargetPath -eq $newExe)) "shortcut points at the new app: $lnk"
  }
  $runValue = $null
  for ($n = 0; $n -lt 40 -and -not $runValue; $n++) { $runValue = (Get-ItemProperty $runKey -ErrorAction SilentlyContinue).'Sticky Reminders'; if (-not $runValue) { Start-Sleep -Milliseconds 500 } }
  Check ($runValue -like "*$newExe*--login*") "starts with Windows (per user): $runValue"
  $stale = @((Get-ItemProperty $runKey).PSObject.Properties | Where-Object { $_.Value -like '*Programs\sticky-reminders*' })
  Check ($stale.Count -eq 0) 'no start-with-Windows entry points at the old program'
  if ($OldInstaller) {
    $c = Get-Content $claude -Raw | ConvertFrom-Json
    $e = $c.mcpServers.'sticky-reminders'
    Check (($e.command -eq $newExe) -and (($e.args -join ' ') -eq '--mcp') -and (-not $e.env)) "Claude Desktop now runs: `"$($e.command)`" $($e.args -join ' ')"
    Check (($c.theme -eq 'dark') -and ($c.mcpServers.other.command -eq 'npx')) "Claude Desktop's other settings untouched"
    Check (Test-Path "$claude.bak") "backup of Claude Desktop's settings kept"
  }
}

Stage 'Claude (MCP) through the installed exe, a windowless program talking over pipes' {
  $psi = [System.Diagnostics.ProcessStartInfo]::new($newExe, '--mcp')
  $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
  $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true
  $psi.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false); $psi.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
  $m = [System.Diagnostics.Process]::Start($psi)
  $script:rpcId = 0
  function Rpc([string]$method, $params) {
    $script:rpcId++
    $m.StandardInput.WriteLine((([ordered]@{ jsonrpc = '2.0'; id = $script:rpcId; method = $method; params = $params }) | ConvertTo-Json -Depth 8 -Compress)); $m.StandardInput.Flush()
    $t = $m.StandardOutput.ReadLineAsync()
    if (-not $t.Wait(15000)) { throw "no answer to $method" }
    $t.Result | ConvertFrom-Json
  }
  $init = Rpc 'initialize' @{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'ci'; version = '1' } }
  Check ($init.result.serverInfo.name -eq 'sticky-reminders') "initialize answered (server version $($init.result.serverInfo.version))"
  $tools = (Rpc 'tools/list' @{}).result.tools
  Check (($tools.name -join ',') -eq 'add_reminder,list_reminders,complete_reminder,snooze_reminder,update_reminder,move_reminder,delete_reminder') 'the same seven tools as before'
  $add = Rpc 'tools/call' @{ name = 'add_reminder'; arguments = @{ title = 'Added through MCP on Windows'; note = 'CI' } }
  Check ($add.result.content[0].text -like 'Added *') "add_reminder: $($add.result.content[0].text)"
  $list = (Rpc 'tools/call' @{ name = 'list_reminders'; arguments = @{} }).result.content[0].text
  Check (($list -like '*Call the bank*') -and ($list -like '*Added through MCP on Windows*')) 'list_reminders shows the old reminders and the new one'
  $m.StandardInput.Close()
  Check ($m.WaitForExit(5000)) 'server exits when its input closes'
  $seen = $false
  for ($n = 0; $n -lt 40 -and -not $seen; $n++) { $seen = [bool](Tasks | Where-Object { $_.title -eq 'Added through MCP on Windows' -and $_.source -eq 'claude' }); if (-not $seen) { Start-Sleep -Milliseconds 250 } }
  Check $seen 'the running app picked the reminder up from the inbox and saved it'
  Check (-not (Get-ChildItem (Join-Path $data 'inbox') -Filter *.json)) 'inbox is empty again'
  # The command line 1.x registered with Claude Code still reaches the server.
  $psi2 = [System.Diagnostics.ProcessStartInfo]::new($newExe, '"C:\somewhere\resources\mcp\mcp-server.js"')
  $psi2.UseShellExecute = $false; $psi2.CreateNoWindow = $true; $psi2.RedirectStandardInput = $true; $psi2.RedirectStandardOutput = $true
  $m2 = [System.Diagnostics.Process]::Start($psi2)
  $m2.StandardInput.WriteLine('{"jsonrpc":"2.0","id":1,"method":"ping"}'); $m2.StandardInput.Close()
  $t = $m2.StandardOutput.ReadLineAsync()
  Check ($t.Wait(15000) -and ($t.Result -like '*"result"*')) 'an old-style registration (exe + mcp-server.js path) still works'
}

Stage 'After a minute: leftovers of 1.x tidied, reminders untouched' {
  if ($OldInstaller) {
    for ($n = 0; $n -lt 100 -and (Test-Path (Join-Path $data 'Local Storage')); $n++) { Start-Sleep -Seconds 1 }
    Check (-not (Test-Path (Join-Path $data 'Local Storage'))) "1.x browser caches removed from the data folder"
    Check (-not (Test-Path (Join-Path $env:LOCALAPPDATA 'sticky-reminders-updater'))) "1.x updater's download folder removed"
    Say "data folder now: $(MB (DirSize $data)) - $((Get-ChildItem $data -Force | ForEach-Object Name) -join ', ')"
    Check ((Tasks).Count -eq 4) 'all four reminders still there'
  }
}

Stage 'The new version, measured' {
  Say "new installed size: $(MB (DirSize $newDir)) ($((Get-ChildItem $newDir -File | ForEach-Object { "$($_.Name) $(MB $_.Length)" }) -join ', '))"
  $p = Measure-App '2.x' $newExe 'sticky-reminders'
  Say "web view profile kept in %LOCALAPPDATA%\com.stickyreminders.app: $(MB (DirSize (Join-Path $env:LOCALAPPDATA 'com.stickyreminders.app')))"
  if ($p) {
    # Close the window (it hides); after 90 s out of sight the app lets the web view go.
    [Win.User32]::PostMessage($p.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Seconds 110
    $p.Refresh()
    Check (-not $p.HasExited) 'app is still running after its window was closed'
    $u = Usage $p.Id
    Say "2.x idle, window closed for 110 s: $($u.n) processes ($($u.names)); memory $(MB $u.private) private working set, $(MB $u.ws) working set"
    Soft ($u.n -eq 1) 'web view processes are gone while the window is closed'
    Start-Sleep -Seconds 60
    $u2 = Usage $p.Id
    Say ("2.x idle CPU with the window closed: {0:N0} ms of CPU in 60 s ({1:N2}% of one core)" -f ($u2.cpu - $u.cpu), (($u2.cpu - $u.cpu) / 600))
    # Starting it again asks the running copy to show its window, which it has to rebuild.
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Process $newExe
    $w = WaitWindow $p 30000
    Check ($w -ge 0) "window came back after being unloaded (in $([int]$sw.ElapsedMilliseconds) ms)"
    Check (@(Get-Process -Name 'sticky-reminders').Count -eq 1) 'still a single instance'
    # An MCP add while the window is closed and unloaded pops it back up.
  }
}

Stage 'Updating over itself: Setup.exe --updated /S /UPDATE --force-run (app running)' {
  $before = Tasks | ConvertTo-Json -Depth 6 -Compress
  $old = @(Get-Process -Name 'sticky-reminders' -ErrorAction SilentlyContinue | ForEach-Object Id)
  $code = Run $Installer @('--updated', '/S', '/UPDATE', '--force-run')
  Check ($code -eq 0) 'installer succeeded'
  $p = $null
  for ($n = 0; $n -lt 100 -and -not $p; $n++) { $p = Get-Process -Name 'sticky-reminders' -ErrorAction SilentlyContinue | Where-Object { $old -notcontains $_.Id } | Select-Object -First 1; if (-not $p) { Start-Sleep -Milliseconds 200 } }
  Check ($null -ne $p) 'the app was closed, replaced and started again'
  if ($p) { Check ((WaitWindow $p) -ge 0) 'its window is back' }
  Start-Sleep -Seconds 3
  Check ((Tasks | ConvertTo-Json -Depth 6 -Compress) -eq $before) 'reminders unchanged'
}

Stage 'Uninstall' {
  Run (Join-Path $newDir 'uninstall.exe') @('/S') | Out-Null
  for ($n = 0; $n -lt 60 -and (Test-Path $newExe); $n++) { Start-Sleep -Milliseconds 500 }
  Check (-not (Test-Path $newExe)) 'program removed'
  Check (-not (Test-Path "$uninst\Sticky Reminders")) 'uninstall entry removed'
  Check (-not (Get-ItemProperty $runKey -ErrorAction SilentlyContinue).'Sticky Reminders') 'start-with-Windows entry removed'
  Check ((Test-Path $file) -and ((Tasks).Count -eq 4)) 'reminders are kept for a reinstall'
}

Say ""
Say $(if ($failed) { "$failed check(s) FAILED" } else { 'All checks passed' })
exit $(if ($failed) { 1 } else { 0 })
