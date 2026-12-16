# Checks a freshly built installer on a real Windows machine (used by CI):
#   - installs version 1.0.2, then runs the new installer exactly as 1.0.2's
#     updater would, and checks the move: old program gone, reminders intact,
#     new app running, Claude still connected
#   - talks to the installed exe's Claude (MCP) server over stdin/stdout
#   - measures both versions: size, time to window, memory, idle CPU
#   - drives the real window with the keyboard and mouse (sizes, typing, drag
#     to snap, hide, global shortcut) and takes screenshots of both versions
#   - checks an update over itself and the uninstaller
# Writes a plain-text report; exits 1 if any check failed. Checks that depend on
# the test machine having a normal interactive desktop are reported but don't fail the run.
param(
  [Parameter(Mandatory)][string]$Installer,
  [string]$OldInstaller = '',
  [string]$Report = 'windows-check.txt',
  [string]$Shots = 'shots'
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

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class AppWin {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
  // The window as it is drawn: without the invisible border Windows keeps around it for resizing.
  public static bool Seen(IntPtr h, out RECT r) { return DwmGetWindowAttribute(h, 9, out r, 16) == 0 || GetWindowRect(h, out r); }
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  // The app's real window: visible, titled "Sticky Reminders" (or "Sticky Reminders (3)"), with some area. (Process.MainWindowHandle
  // is no use here: the app also owns invisible zero-sized helper windows that count as "visible".)
  public static IntPtr Find(int pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p); RECT r;
      if (p == (uint)pid && IsWindowVisible(h) && GetWindowRect(h, out r) && r.R - r.L > 50 && r.B - r.T > 50) {
        var s = new StringBuilder(128); GetWindowText(h, s, 128);
        if (s.ToString() == "Sticky Reminders" || s.ToString().StartsWith("Sticky Reminders (")) { found = h; return false; }
      }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  public static string Title(int pid) { var s = new StringBuilder(128); GetWindowText(Find(pid), s, 128); return s.ToString(); }
}
'@
$Shots = [System.IO.Path]::GetFullPath($Shots); New-Item -ItemType Directory -Force -Path $Shots | Out-Null

# The visible window's place on screen as "x,y WxH" (empty if it has no visible window).
function WinRect([System.Diagnostics.Process]$p) {
  $r = New-Object 'AppWin+RECT'; $h = [AppWin]::Find($p.Id)
  if ($h -eq [IntPtr]::Zero -or -not [AppWin]::Seen($h, [ref]$r)) { return '' }
  "$($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T)"
}
# Where each size should be on this machine's main screen (the arithmetic of src-tauri/src/layout.rs at 100% scaling).
function Expected([string]$mode) {
  $wa = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea; $m = 12
  $rd = { param($v) [int][math]::Round($v, [MidpointRounding]::AwayFromZero) }
  $w = [math]::Min($wa.Width - 2 * $m, [math]::Max(380, (& $rd ($wa.Width * 0.316)))); $h = [math]::Min($wa.Height - 2 * $m, [math]::Max(300, (& $rd ($wa.Height * 0.316))))
  switch ($mode) {
    'tall'   { "$($wa.X + $wa.Width - $w - $m),$($wa.Y + $m) ${w}x$($wa.Height - 2 * $m)" }
    'centre' { $cw = [math]::Min($wa.Width - 48, [math]::Max(560, (& $rd ($wa.Width * 0.46)))); $ch = [math]::Min($wa.Height - 48, (& $rd ($wa.Height * 0.78)))
               "$($wa.X + (& $rd (($wa.Width - $cw) / 2))),$($wa.Y + (& $rd (($wa.Height - $ch) / 2))) ${cw}x$ch" }
    'full'   { "$($wa.X),$($wa.Y) $($wa.Width)x$($wa.Height)" }
    default  { "$($wa.X + $wa.Width - $w - $m),$($wa.Y + $wa.Height - $h - $m) ${w}x$h" }
  }
}
function WaitRect([System.Diagnostics.Process]$p, [string]$want, [int]$ms = 4000) {
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $ms -and (WinRect $p) -ne $want) { Start-Sleep -Milliseconds 100 }
  (WinRect $p) -eq $want
}
function Shot([System.Diagnostics.Process]$p, [string]$name) {
  try {
    $r = New-Object 'AppWin+RECT'
    if (-not [AppWin]::Seen([AppWin]::Find($p.Id), [ref]$r)) { throw 'no window' }
    # a little of the desktop around it too, so stray borders would show
    $r.L -= 10; $r.T -= 10; $r.R += 10; $r.B += 10
    $w = $r.R - $r.L; $h = $r.B - $r.T
    $bmp = New-Object System.Drawing.Bitmap $w, $h; $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size); $g.Dispose()
    $bmp.Save((Join-Path $Shots "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    # A small JPEG as well (at most 640 wide, about 13 KB), small enough to attach to the commit as text.
    if ($w -gt 640) { $small = New-Object System.Drawing.Bitmap $bmp, 640, ([int]($h * 640 / $w)); $bmp.Dispose(); $bmp = $small }
    $codec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { $_.MimeType -eq 'image/jpeg' }
    $jpg = Join-Path $Shots "$name.jpg"
    foreach ($q in 70, 55, 40, 28, 18) {
      $ep = New-Object System.Drawing.Imaging.EncoderParameters 1
      $ep.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality, [long]$q)
      $bmp.Save($jpg, $codec, $ep)
      if ((Get-Item $jpg).Length -le 13000) { break }
    }
    $bmp.Dispose()
    Say "screenshot ${name}: ${w}x$h"
  } catch { Say "note  screenshot $name failed: $($_.Exception.Message)" }
}
function Keys([string]$k) { [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 500 }
function Mouse([int]$x, [int]$y, [string]$what = 'move') {
  [AppWin]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 30
  if ($what -eq 'down') { [AppWin]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero) }
  if ($what -eq 'up') { [AppWin]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero) }
  if ($what -eq 'click') { [AppWin]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [AppWin]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero) }
}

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
    own = ($ps | Where-Object { $_.Id -eq $root } | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  }
}
function WaitWindow([System.Diagnostics.Process]$p, [int]$timeoutMs = 40000) {
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
    if ($p.HasExited) { return -1 }
    if ([AppWin]::Find($p.Id) -ne [IntPtr]::Zero) { return $sw.ElapsedMilliseconds }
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
  $trace = Join-Path $env:TEMP 'sticky-trace.txt'
  for ($i = 0; $i -lt 6; $i++) {
    StopAll $procName
    Remove-Item $trace -ErrorAction SilentlyContinue; $env:STICKY_TRACE = $trace
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = [System.Diagnostics.Process]::Start($exe)
    $w = WaitWindow $p
    $env:STICKY_TRACE = ''
    if ($w -lt 0) { Say "note  ${label}: no window appeared on run $i"; continue }
    $times += [int]$sw.ElapsedMilliseconds
  }
  if (-not $times.Count) { Say "note  ${label}: could not time start-up"; return $null }
  $warm = @($times | Select-Object -Skip 1 | Sort-Object)
  $median = if ($warm.Count) { $warm[[int][math]::Floor(($warm.Count - 1) / 2)] } else { $times[0] }
  Say "$label start to window: first $($times[0]) ms, then $($warm -join ', ') ms (median $median ms)"
  if (Test-Path $trace) { Start-Sleep -Milliseconds 300; Say "$label where the time went (ms since the program started): $(((Get-Content $trace) | ForEach-Object { $_.Trim() }) -join ' | ')" }
  # Both versions look for updates a minute after starting; measure once that is out of the way.
  Start-Sleep -Seconds 90
  $a = Usage $p.Id
  Start-Sleep -Seconds 60
  $b = Usage $p.Id
  Start-Sleep -Seconds 60
  $c = Usage $p.Id
  Say "$label idle, window showing: $($b.n) processes ($($b.names)); memory $(MB $b.private) private working set, $(MB $b.ws) working set"
  Say ("$label idle CPU, window showing: {0:N0} ms of CPU in one minute, {1:N0} ms in the next ({2:N2}% of one core; the main process used {3:N0} ms of the {4:N0})" -f ($b.cpu - $a.cpu), ($c.cpu - $b.cpu), (($c.cpu - $a.cpu) / 1200), ($c.own - $a.own), ($c.cpu - $a.cpu))
  $p
}
function Tasks { (Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json).tasks }
# Add a reminder the way Claude does: one call to the installed exe's MCP server.
function core-add([string]$title) {
  $psi = [System.Diagnostics.ProcessStartInfo]::new($newExe, '--mcp')
  $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true
  $m = [System.Diagnostics.Process]::Start($psi)
  $m.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 1; method = 'tools/call'; params = @{ name = 'add_reminder'; arguments = @{ title = $title } } } | ConvertTo-Json -Depth 6 -Compress))
  $m.StandardInput.Close(); [void]$m.StandardOutput.ReadToEndAsync().Wait(10000); [void]$m.WaitForExit(5000)
}

$wv = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv
$os = (Get-CimInstance Win32_OperatingSystem)
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1)
Say "Machine: $($os.Caption) $($os.Version), $($cpu.Name.Trim()), $($cpu.NumberOfLogicalProcessors) logical processors, $([math]::Round($os.TotalVisibleMemorySize / 1MB, 1)) GB RAM, WebView2 runtime $wv"
Say "New installer: $(MB (Get-Item $Installer).Length) ($((Get-Item $Installer).Length) bytes)"

Stage 'Reminders as version 1.0.2 left them' {
  New-Item -ItemType Directory -Force -Path (Join-Path $data 'inbox') | Out-Null
  # The completed one was ticked an hour ago (completed reminders are cleared after a week).
  $seed = [ordered]@{
    version = 1
    tasks = @(
      [ordered]@{ id = '3fa9c1d2'; title = 'Call the bank'; note = 'Today 3pm'; urgent = $true; source = 'claude'; color = 2; created = 1797246000000; done = $false; snoozeUntil = $null },
      [ordered]@{ id = 'aa11bb22'; title = "Book MOT `u{2014} caf`u{e9}"; note = ''; urgent = $false; source = 'me'; color = 0; created = 1797246000001; done = $true; snoozeUntil = $null; doneAt = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() - 3600000 },
      [ordered]@{ id = 'cc33dd44'; title = 'Back in 2040'; note = ''; urgent = $false; source = 'me'; color = 3; created = 1797246000002; done = $false; snoozeUntil = 2208988800000 }
    )
    prefs = [ordered]@{ mode = 'corner'; nudges = $false; interval = 60; dailyTime = '09:00'; weekends = $false; startHour = 8; endHour = 17; sound = $false; onTop = $false; snap = $true; welcomed = $true; unloadAfterSeconds = 60; autoGrow = $false }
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
    if ($script:oldProc) { Say "1.0.2 window: $(WinRect $script:oldProc) (expected corner: $(Expected 'corner'))"; Shot $script:oldProc 'v1-corner' }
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
  $wvData = Join-Path $env:LOCALAPPDATA 'com.stickyreminders.app\EBWebView'
  $big = Get-ChildItem $wvData -Recurse -File -Force -ErrorAction SilentlyContinue | Group-Object { $_.FullName.Substring($wvData.Length + 1).Split('\')[0..1] -join '\' } |
    ForEach-Object { [pscustomobject]@{ n = $_.Name; s = ($_.Group | Measure-Object Length -Sum).Sum } } | Sort-Object s -Descending | Select-Object -First 6
  Say "web view profile kept in %LOCALAPPDATA%\com.stickyreminders.app: $(MB (DirSize (Join-Path $env:LOCALAPPDATA 'com.stickyreminders.app'))) (largest: $(($big | ForEach-Object { "$($_.n) $(MB $_.s)" }) -join ', '))"
  if ($p) {
    # Close the window (it hides); after 90 s out of sight the app lets the web view go.
    [AppWin]::PostMessage([AppWin]::Find($p.Id), 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Seconds 2
    Check ((WinRect $p) -eq '') 'closing the window hides it'
    Start-Sleep -Seconds 78
    Check (-not $p.HasExited) 'app is still running after its window was closed'
    $u = Usage $p.Id
    Say "2.x idle, window closed for 80 s (unloads after 60 s in this test; 5 minutes normally): $($u.n) processes ($($u.names)); memory $(MB $u.private) private working set, $(MB $u.ws) working set"
    Check ($u.n -eq 1) 'web view processes are gone while the window is closed'
    Start-Sleep -Seconds 60
    $u2 = Usage $p.Id
    Say ("2.x idle CPU with the window closed: {0:N0} ms of CPU in 60 s ({1:N2}% of one core)" -f ($u2.cpu - $u.cpu), (($u2.cpu - $u.cpu) / 600))
    # Starting it again asks the running copy to show its window, which it has to rebuild.
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Process $newExe
    $w = WaitWindow $p 30000
    Check ($w -ge 0) "window came back after being unloaded (in $([int]$sw.ElapsedMilliseconds) ms)"
    Check (@(Get-Process -Name 'sticky-reminders').Count -eq 1) 'still a single instance'
  }
}

Stage 'Driving the real window with keyboard and mouse' {
  $wa = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  Say "main screen work area: $($wa.X),$($wa.Y) $($wa.Width)x$($wa.Height)"
  $p = Get-Process -Name 'sticky-reminders' | Select-Object -First 1
  if (-not $p) { $p = Start-Process $newExe -PassThru }
  if ((WaitWindow $p 15000) -lt 0) { Start-Process $newExe; [void](WaitWindow $p 15000) }
  Start-Sleep -Seconds 2
  Soft (WaitRect $p (Expected 'corner')) "window is in the bottom-right corner: $(WinRect $p) (expected $(Expected 'corner'))"
  Shot $p 'v2-corner'
  [AppWin]::SetForegroundWindow([AppWin]::Find($p.Id)) | Out-Null; Start-Sleep -Milliseconds 500
  $r = (WinRect $p) -split '[, x]'; Mouse ([int]$r[0] + 200) ([int]$r[1] + 120) 'click'; Start-Sleep -Milliseconds 400
  Keys '^2'; Soft (WaitRect $p (Expected 'tall')) "Ctrl+2 tall: $(WinRect $p) (expected $(Expected 'tall'))"
  Keys '^3'; Soft (WaitRect $p (Expected 'centre')) "Ctrl+3 centre: $(WinRect $p) (expected $(Expected 'centre'))"
  Keys '^4'; Soft (WaitRect $p (Expected 'full')) "Ctrl+4 full screen: $(WinRect $p) (expected $(Expected 'full'))"
  Keys '^1'; Soft (WaitRect $p (Expected 'corner')) "Ctrl+1 corner: $(WinRect $p)"
  Keys 'n'; Keys '!Typed on Windows~'
  $typed = $false
  for ($n = 0; $n -lt 20 -and -not $typed; $n++) { $typed = [bool](Tasks | Where-Object { $_.title -eq 'Typed on Windows' -and $_.urgent }); if (-not $typed) { Start-Sleep -Milliseconds 250 } }
  Soft $typed 'typed a reminder into the window; saved as urgent'
  Keys '{ESC}'
  Shot $p 'v2-typed'
  # Drag the title area to the middle of the screen: the window should snap to the centre size.
  $r = (WinRect $p) -split '[, x]'; $x = [int]$r[0] + 100; $y = [int]$r[1] + 18
  Mouse $x $y 'down'
  $tx = $wa.X + [int]($wa.Width * 0.40); $ty = $wa.Y + [int]($wa.Height * 0.45)
  for ($i = 1; $i -le 20; $i++) { Mouse ($x + ($tx - $x) * $i / 20) ($y + ($ty - $y) * $i / 20); Start-Sleep -Milliseconds 25 }
  Start-Sleep -Milliseconds 300
  $during = WinRect $p
  Mouse $tx $ty 'up'
  Soft ($during -ne (Expected 'corner')) "dragging by the title moved the window (to $during)"
  Soft (WaitRect $p (Expected 'centre') 5000) "let go in the middle: snapped to centre: $(WinRect $p) (expected $(Expected 'centre'))"
  Soft ((Get-Content $file -Raw | ConvertFrom-Json).prefs.mode -eq 'centre') 'size remembered as centre'
  # Double-click the title: full screen, and back.
  $r = (WinRect $p) -split '[, x]'; $x = [int]$r[0] + 100; $y = [int]$r[1] + 18
  Mouse $x $y 'click'; Start-Sleep -Milliseconds 60; Mouse $x $y 'click'
  Soft (WaitRect $p (Expected 'full')) "double-click on the title: full screen: $(WinRect $p)"
  Shot $p 'v2-full'
  Keys '^1'; Soft (WaitRect $p (Expected 'corner')) "back to the corner: $(WinRect $p)"
  # Esc hides; Ctrl+Alt+R brings it back from anywhere.
  $r = (WinRect $p) -split '[, x]'; Mouse ([int]$r[0] + 200) ([int]$r[1] + 120) 'click'; Start-Sleep -Milliseconds 300
  Keys '{ESC}'; Start-Sleep -Milliseconds 500
  Soft ((WinRect $p) -eq '') 'Esc hid the window'
  Keys '^%r'
  Soft ((WaitWindow $p 8000) -ge 0) 'Ctrl+Alt+R (global shortcut) showed it again'
  Start-Sleep -Seconds 1
  # Claude adds a reminder while the window is showing: banner at the top.
  core-add 'Shown with a banner'
  Start-Sleep -Seconds 3
  Shot $p 'v2-claude-added'
}

Stage 'Layouts: by day, own sections, and back to one list' {
  $p = Get-Process -Name 'sticky-reminders' | Select-Object -First 1
  function Saved { Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json }
  # A settings change, dropped in the inbox the way the tray and Claude make changes.
  function Inbox($op) {
    $tmp = Join-Path $data 'inbox\layout.tmp'
    [System.IO.File]::WriteAllText($tmp, ($op | ConvertTo-Json -Depth 6 -Compress), [System.Text.UTF8Encoding]::new($false))
    Move-Item $tmp (Join-Path $data "inbox\$([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())-check.json")
  }
  function Until([scriptblock]$ok, [int]$ms = 6000) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $ms) { try { if (& $ok) { return $true } } catch {}; Start-Sleep -Milliseconds 250 }
    $false
  }
  $before = Tasks | ConvertTo-Json -Depth 6 -Compress
  $ids = (Tasks).id -join ','
  Inbox @{ op = 'prefs'; prefs = @{ layout = 'days' } }
  Check (Until { (Saved).prefs.layout -eq 'days' }) 'layout set to "by day"'
  Check ((Tasks | ConvertTo-Json -Depth 6 -Compress) -eq $before) '... every reminder exactly as before'
  $tomorrow = (Get-Date).AddDays(1).ToString('yyyy-MM-dd')
  # Claude files one under tomorrow.
  $psi = [System.Diagnostics.ProcessStartInfo]::new($newExe, '--mcp')
  $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true
  $m = [System.Diagnostics.Process]::Start($psi)
  $m.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 1; method = 'tools/call'; params = @{ name = 'add_reminder'; arguments = @{ title = 'Filed for tomorrow'; day = 'tomorrow' } } } | ConvertTo-Json -Depth 6 -Compress))
  $m.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 2; method = 'tools/call'; params = @{ name = 'list_reminders'; arguments = @{} } } | ConvertTo-Json -Depth 6 -Compress))
  $m.StandardInput.Close(); $out = $m.StandardOutput.ReadToEndAsync(); [void]$out.Wait(10000); [void]$m.WaitForExit(5000)
  Check (($out.Result -like '*Filed for tomorrow*, under *') -and ($out.Result -like '*Laid out by day.*') -and ($out.Result -like '*Tomorrow (*')) 'MCP: add_reminder with a day, and list_reminders grouped by day'
  Check (Until { (Tasks | Where-Object { $_.title -eq 'Filed for tomorrow' }).day -eq $tomorrow }) "the app filed it under tomorrow ($tomorrow)"
  $today = @(Tasks | Where-Object { -not $_.done -and -not $_.snoozeUntil -and -not ($_.day -gt (Get-Date).ToString('yyyy-MM-dd')) }).Count
  Soft (Until { [AppWin]::Title($p.Id) -eq "Sticky Reminders ($today)" } 3000) "the count in the window's title is today's ($today): $([AppWin]::Title($p.Id))"
  # Typed in the window: a day with no time files it under that day, in sight.
  [AppWin]::SetForegroundWindow([AppWin]::Find($p.Id)) | Out-Null; Start-Sleep -Milliseconds 500
  $r = (WinRect $p) -split '[, x]'; Mouse ([int]$r[0] + 200) ([int]$r[1] + 120) 'click'; Start-Sleep -Milliseconds 400
  Keys 'n'; Keys 'Typed for tomorrow tomorrow~'
  Soft (Until { $t = Tasks | Where-Object { $_.title -eq 'Typed for tomorrow' }; $t -and ($t.day -eq $tomorrow) -and (-not $t.snoozeUntil) } 5000) 'typed "… tomorrow" into the window: filed under tomorrow, not snoozed'
  Keys '{ESC}'
  Keys '^2'; Soft (WaitRect $p (Expected 'tall')) "Ctrl+2 tall: $(WinRect $p)"
  Start-Sleep -Seconds 1; Shot $p 'v2-days'
  Inbox @{ op = 'prefs'; prefs = @{ layout = 'custom' } }
  Check (Until { (Saved).prefs.layout -eq 'custom' -and (Saved).prefs.sections[0].name -eq 'To do' }) 'layout set to "own sections": one section, "To do", to start with'
  Start-Sleep -Seconds 1; Shot $p 'v2-sections'
  Inbox @{ op = 'prefs'; prefs = @{ layout = 'list' } }
  Check (Until { (Saved).prefs.layout -eq 'list' }) 'back to one list'
  $was = $ids -split ','
  Check ((@((Tasks).id | Where-Object { $was -contains $_ }) -join ',') -eq $ids) 'the reminders from before are in the same order'
  Keys '^1'; Soft (WaitRect $p (Expected 'corner')) "back to the corner: $(WinRect $p)"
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
  for ($n = 0; $n -lt 80 -and ((Test-Path $newExe) -or (Test-Path "$uninst\Sticky Reminders")); $n++) { Start-Sleep -Milliseconds 500 }
  Start-Sleep -Seconds 2
  Check (-not (Test-Path $newExe)) 'program removed'
  Check (-not (Test-Path "$uninst\Sticky Reminders")) 'uninstall entry removed'
  Check (-not (Get-ItemProperty $runKey -ErrorAction SilentlyContinue).'Sticky Reminders') 'start-with-Windows entry removed'
  Check ((Test-Path $file) -and ((Tasks).Count -ge 4)) "reminders are kept for a reinstall ($((Tasks).Count) of them)"
}

Say ""
Say $(if ($failed) { "$failed check(s) FAILED" } else { 'All checks passed' })
exit $(if ($failed) { 1 } else { 0 })
