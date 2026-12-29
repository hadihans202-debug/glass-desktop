# Shared by install-v2, switch-to-v2, rollback-to-v1 and uninstall-v2. Dot-source it, then call New-Context.
#
# Real mode changes Program Files, Task Scheduler and running apps, so it needs an admin PowerShell.
# -Root <dir> runs the very same steps against a fake tree instead (no admin, nothing real is touched):
#   <Root>\Program Files\G14 Tools\...   the install folders
#   <Root>\LocalAppData\GlassV2\...      V2's own settings, logs, cache
#   <Root>\Tasks\<name>.json             a scheduled task: { Execute, Arguments, RunLevel, Enabled }
#   <Root>\Processes\<name>.json         a running app:    { Hung, QuitsWhenAsked }
#   <Root>\foreground.txt                "fullscreen" = a game is in front
#   <Root>\Faults\<name>                 crash-<exe> (that app dies right after it starts), die-<step> (the script stops there)
#   <Root>\desktop-log.txt               what the desktop repair would have done
#   <Root>\RecycleBin\                   where uninstall "recycles" to
#   <Root>\Notifications.json            Windows' per-app banner switches: { "<app id>": ShowBanner value or null }
# -WhatIf (both modes): prints every change and makes none.

Set-StrictMode -Version 3
$ErrorActionPreference = 'Stop'

$V1Tasks = @('GHelper Mode Picker', 'Glass Desktop')            # V1's sign-in tasks (Highest), as START-HERE.md
$V2Glass = '\GlassV2\Glass V2'
$V2Picker = '\GlassV2\ModePicker V2'
$V2Helper = '\GlassV2\ModePicker Helper'                         # same name ModePicker V2 uses (helper/win.rs)
$V2Tasks = @($V2Glass, $V2Picker, $V2Helper)
$V1Apps = @('ModePicker', 'Glass')                               # ModePicker first: it restarts a Glass that dies
$V2Apps = @('GlassV2', 'ModePickerV2', 'GlassV2Friday')
$V1TaskApp = @{ 'GHelper Mode Picker' = 'ModePicker'; 'Glass Desktop' = 'Glass' }

function New-Context([string]$Root) {
    $fake = [bool]$Root
    if ($fake) {
        $Root = [IO.Path]::GetFullPath($Root)
        $pf = Join-Path $Root 'Program Files'
        $lad = Join-Path $Root 'LocalAppData'
    } else {
        $pf = $env:ProgramFiles
        $lad = $env:LOCALAPPDATA
        $me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
        if (-not $WhatIfPreference -and -not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw 'Run this from an admin PowerShell (it changes Program Files and Task Scheduler). Nothing was changed.'
        }
    }
    $v2 = Join-Path $pf 'G14 Tools\GlassV2'
    [pscustomobject]@{
        Fake       = $fake
        Root       = $Root
        V1Dir      = Join-Path $pf 'G14 Tools\ModePicker'
        V1Settings = Join-Path $pf 'G14 Tools\ModePicker\Glass\glass-settings.txt'
        V2Dir      = $v2
        V2Data     = Join-Path $lad 'GlassV2'
        State      = Join-Path $v2 'switch-state.json'
    }
}

# Every change goes through here, so -WhatIf shows it and skips it.
function Invoke-Change([string]$What, [scriptblock]$Do) {
    if ($WhatIfPreference) { Write-Host "WhatIf: $What"; return }
    Write-Host "  $What"
    & $Do
}

# Rehearsal only: stop the script at a named step, as a crash or power cut would.
function Test-Fault([string]$Name) {
    if ($Ctx.Fake -and (Test-Path -LiteralPath (Join-Path $Ctx.Root "Faults\$Name"))) { throw "fault injected: $Name" }
}

function Get-FakePath([string]$Kind, [string]$Name) {
    Join-Path $Ctx.Root ("$Kind\" + ($Name.Trim('\') -replace '\\', '_') + '.json')
}
# '\GlassV2\Glass V2' -> @{ TaskPath = '\GlassV2\'; TaskName = 'Glass V2' }, for splatting into the *-ScheduledTask cmdlets.
function Split-Task([string]$Name) {
    $i = $Name.LastIndexOf('\')
    @{ TaskPath = $(if ($i -le 0) { '\' } else { $Name.Substring(0, $i + 1) }); TaskName = $Name.Substring($i + 1) }
}
function Write-Json($Path, $Value) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    $Value | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $Path -Encoding UTF8
}

# ---------- build output ----------

# Build output name -> installed name (install-v2 copies them, update-v2 swaps them).
$Payload = [ordered]@{ 'GlassV2.exe' = 'GlassV2.exe'; 'ModePickerV2.exe' = 'ModePickerV2.exe'; 'GlassV2Friday.exe' = 'GlassV2Friday.exe'
    'settings.rows' = 'GlassV2Extra.rows' }     # FRIDAY's settings pages (private/friday/PORT.md)

# Release build into GlassV2\target\install-stage (+ ModePicker V2, + FRIDAY when its source is there). Returns that folder.
function Invoke-Build([switch]$ModePicker, [switch]$NoFriday) {
    $repo = Split-Path $PSScriptRoot      # GlassV2\
    $out = Join-Path $repo 'target\install-stage'
    Invoke-Change "Release build -> $out" {
        & (Join-Path $repo 'build.ps1') -Out $out
        if ($ModePicker) { Copy-Item -LiteralPath (Join-Path $repo 'target\release\ModePickerV2.exe') -Destination $out }
        $friday = Join-Path $repo 'private\friday'
        if (-not $NoFriday -and (Test-Path -LiteralPath (Join-Path $friday 'Cargo.toml'))) {
            Push-Location -LiteralPath $friday
            try { cargo build --release --locked; if ($LASTEXITCODE -ne 0) { throw 'FRIDAY release build failed.' } } finally { Pop-Location }
            Copy-Item -LiteralPath (Join-Path $friday 'target\release\GlassV2Friday.exe'), (Join-Path $friday 'settings.rows') -Destination $out
        }
    }
    $out
}

# ---------- scheduled tasks ----------

# $null if the task does not exist, else { Enabled, Execute, Arguments }.
function Get-Task([string]$Name) {
    if ($Ctx.Fake) {
        $p = Get-FakePath 'Tasks' $Name
        if (-not (Test-Path -LiteralPath $p)) { return $null }
        return Get-Content -LiteralPath $p -Raw | ConvertFrom-Json
    }
    $n = Split-Task $Name
    $t = Get-ScheduledTask @n -ErrorAction SilentlyContinue
    if (-not $t) { return $null }
    [pscustomobject]@{ Enabled = ($t.State -ne 'Disabled'); Execute = $t.Actions[0].Execute; Arguments = $t.Actions[0].Arguments }
}

function Set-TaskEnabled([string]$Name, [bool]$On) {
    $t = Get-Task $Name
    if (-not $t -or $t.Enabled -eq $On) { return }
    Invoke-Change "$(if ($On) { 'Enable' } else { 'Disable' }) task '$Name'" {
        if ($Ctx.Fake) { $t.Enabled = $On; Write-Json (Get-FakePath 'Tasks' $Name) $t; return }
        $n = Split-Task $Name
        if ($On) { Enable-ScheduledTask @n | Out-Null } else { Disable-ScheduledTask @n | Out-Null }
    }
}

# Grant only this interactive account read/write on its own limited Glass task.
# Preserve all other ACEs. Never change the helper, folder, owner or executable ACL.
function Get-GlassTaskDacl($Definition, [string]$Exe, [string]$Sddl, [Security.Principal.SecurityIdentifier]$Sid) {
    $p = $Definition.Principal
    if ($p.RunLevel -ne 0 -or $p.LogonType -ne 3 -or $Definition.Actions.Count -ne 1) { throw 'Unexpected Glass task principal or actions' }
    $a = $Definition.Actions.Item(1)
    if ($a.Type -ne 0 -or $a.Path -ne $Exe -or $a.Arguments -ne '--shell') { throw 'Unexpected Glass task command' }
    $user = if ($p.UserId -match '^S-1-') { $p.UserId } else { ([Security.Principal.NTAccount]::new($p.UserId)).Translate([Security.Principal.SecurityIdentifier]).Value }
    if ($user -ne $Sid.Value -or !$Sddl) { throw 'Unexpected Glass task account or permissions' }
    # Scheduler can put the explicit user rule after inherited entries.
    # Edit that one grant in place without reordering any inherited or deny rules.
    $d = [Security.AccessControl.RawSecurityDescriptor]::new($Sddl)
    if (!$d.DiscretionaryAcl -or !$d.DiscretionaryAcl.Count) { throw 'Missing Glass task ACL' }
    $mask = 0x12019f
    $found = $false
    foreach ($ace in $d.DiscretionaryAcl) {
        if ($ace.AceType -eq 'AccessAllowed' -and $ace.AceFlags -eq 'None' -and $ace.SecurityIdentifier -eq $Sid) {
            $ace.AccessMask = $ace.AccessMask -bor $mask
            $found = $true
            break
        }
    }
    if (!$found) {
        $d = [Security.AccessControl.CommonSecurityDescriptor]::new($false,$false,$Sddl)
        if (!$d.IsDiscretionaryAclCanonical) { throw 'Unrecognized Glass task ACL' }
        $d.DiscretionaryAcl.AddAccess('Allow',$Sid,$mask,'None','None')
    }
    $d.GetSddlForm([Security.AccessControl.AccessControlSections]::Access)
}
# Only a convenience: without it the sign-in switch asks the admin helper. So a failure warns and never
# stops an install or rolls back a healthy update.
function Grant-GlassTaskToggle {
    [CmdletBinding()] param()
    if ($Ctx.Fake -or !(Get-Task $V2Glass)) { return }
    try {
        Invoke-Change 'Allow this user to toggle the limited Glass sign-in task' {
            $svc = New-Object -ComObject Schedule.Service
            $svc.Connect()
            $n = Split-Task $V2Glass
            $task = $svc.GetFolder($n.TaskPath.TrimEnd('\')).GetTask($n.TaskName)
            $old = $task.GetSecurityDescriptor(4)
            $next = Get-GlassTaskDacl $task.Definition (Join-Path $Ctx.V2Dir 'GlassV2.exe') $old ([Security.Principal.WindowsIdentity]::GetCurrent().User)
            if ($next -ne $old) { $task.SetSecurityDescriptor($next, 0x10) }
        }
    } catch {
        Write-Warning "Sign-in switch permission not granted (the switch will ask for admin instead): $($_.Exception.Message)"
    }
}

# Starts Glass's task again 15 s after Windows records a crash of GlassV2.exe (its "Application Error" record):
# by then the crashed shell is gone. A second shell beside a running one just leaves (Shell::claim), so a crash
# of a helper process with the same name changes nothing, and a Glass that was quit on purpose stays quit.
# (Task Scheduler's own "restart if the task fails" does not fire for a program that ends with an error.)
function New-CrashTrigger {
    $t = New-CimInstance -CimClass (Get-CimClass -Namespace root/Microsoft/Windows/TaskScheduler -ClassName MSFT_TaskEventTrigger) -ClientOnly
    $t.Enabled = $true
    $t.Delay = 'PT15S'
    $t.Subscription = '<QueryList><Query Id="0" Path="Application"><Select Path="Application">' +
        "*[System[Provider[@Name='Application Error'] and EventID=1000]] and *[EventData[Data='GlassV2.exe']]" +
        '</Select></Query></QueryList>'
    $t
}

# Creates or updates a sign-in task for this user. A new task starts disabled; an existing one keeps its on/off state.
function Set-Task([string]$Name, [string]$Exe, [string]$Arguments, [string]$RunLevel, [string]$WorkDir) {
    $old = Get-Task $Name
    $on = [bool]($old -and $old.Enabled)
    Invoke-Change "$(if ($old) { 'Update' } else { 'Create (disabled)' }) task '$Name' -> $(Split-Path $Exe -Leaf) $Arguments" {
        if ($Ctx.Fake) {
            Write-Json (Get-FakePath 'Tasks' $Name) ([pscustomobject]@{ Enabled = $on; Execute = $Exe; Arguments = $Arguments; RunLevel = $RunLevel; WorkDir = $WorkDir })
            return
        }
        $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
        $action = if ($Arguments) { New-ScheduledTaskAction -Execute $Exe -Argument $Arguments -WorkingDirectory $WorkDir } else { New-ScheduledTaskAction -Execute $Exe -WorkingDirectory $WorkDir }
        # Task Scheduler starts a program below normal unless told otherwise (its default priority is 7).
        # The apps on screen run at normal priority (4), so other work cannot make them stutter; the helper keeps the default.
        $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew `
            -Priority $(if ($RunLevel -eq 'Limited') { 4 } else { 7 })
        $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel $RunLevel
        $n = Split-Task $Name
        $triggers = @(New-ScheduledTaskTrigger -AtLogOn -User $user)
        if ($Name -eq $V2Glass) { $triggers += New-CrashTrigger }
        Register-ScheduledTask @n -Action $action -Trigger $triggers `
            -Principal $principal -Settings $settings -Force | Out-Null
        if (-not $on) { Disable-ScheduledTask @n | Out-Null }
    }
}

# An install from before the priority fix has its on-screen tasks at Task Scheduler's default (7, below normal).
# Sets an existing task to normal priority (4), and Glass's to start again after a crash; nothing else changes.
# The priority takes effect at the task's next start.
function Set-TaskNormal([string]$Name) {
    if ($Ctx.Fake) { return }
    $n = Split-Task $Name
    $t = Get-ScheduledTask @n -ErrorAction SilentlyContinue
    if (-not $t) { return }
    # as Set-Task: Glass is started again after a crash
    $again = $Name -eq $V2Glass -and -not ($t.Triggers | Where-Object { $_.CimClass.CimClassName -eq 'MSFT_TaskEventTrigger' })
    if ($t.Settings.Priority -eq 4 -and -not $again) { return }
    try {
        Invoke-Change "Run task '$Name' at normal priority$(if ($again) { ', and again after a crash' })" {
            $t.Settings.Priority = 4
            if ($again) { $t.Triggers = @($t.Triggers) + (New-CrashTrigger) }
            Set-ScheduledTask -InputObject $t -ErrorAction Stop | Out-Null
        }
    } catch {
        Write-Warning "Task '$Name' stays at its old priority: $($_.Exception.Message)"
    }
}

function Remove-Task([string]$Name) {
    if (-not (Get-Task $Name)) { return }
    Invoke-Change "Delete task '$Name'" {
        if ($Ctx.Fake) { Remove-Item -LiteralPath (Get-FakePath 'Tasks' $Name); return }
        $n = Split-Task $Name
        Unregister-ScheduledTask @n -Confirm:$false
    }
}

function Start-Task([string]$Name) {
    $t = Get-Task $Name
    if (-not $t -or -not $t.Enabled) { return }
    Invoke-Change "Start task '$Name'" {
        if (-not $Ctx.Fake) { $n = Split-Task $Name; Start-ScheduledTask @n; return }
        $app = [IO.Path]::GetFileNameWithoutExtension($t.Execute)
        if (Test-Path -LiteralPath (Join-Path $Ctx.Root "Faults\crash-$app")) { return }   # started, then died
        Write-Json (Get-FakePath 'Processes' $app) ([pscustomobject]@{ Hung = $false; QuitsWhenAsked = $true })
    }
}

# ---------- running apps ----------

# For an app that ran before the switch although its sign-in task is off (V1's "start at sign-in" switch).
function Start-Exe([string]$Path) {
    Invoke-Change "Start $(Split-Path $Path -Leaf)" {
        if ($Ctx.Fake) { Write-Json (Get-FakePath 'Processes' ([IO.Path]::GetFileNameWithoutExtension($Path))) ([pscustomobject]@{ Hung = $false; QuitsWhenAsked = $true }); return }
        Start-Process -FilePath $Path -WorkingDirectory (Split-Path $Path)
    }
}

# Shell quit events are shared. A second checkout makes even a graceful
# shutdown ambiguous. Validate the entire group before sending any signal.
function Assert-V2Group([string]$Name, $Processes, $Original) {
    $image = Join-Path $Ctx.V2Dir "$Name.exe"
    foreach ($item in $Processes) {
        if ($item.HasExited) { continue }
        if (-not $item.Path -or $item.Path -ne $image) {
            throw "Cannot safely identify all $Name processes. Close other copies first."
        }
        $identity = "$($item.Id)/$($item.StartTime.Ticks)"
        if ($null -ne $Original -and -not $Original.ContainsKey($identity)) {
            throw "$Name restarted during shutdown. Retry the update."
        }
    }
}
function Get-AppGroup([string]$Name, $Original = $null) {
    $items = @(Get-Process -Name $Name -ErrorAction SilentlyContinue)
    if ($Name -in $V2Apps) { Assert-V2Group $Name $items $Original }
    $items | Where-Object { -not $_.HasExited }
}
function Test-App([string]$Name) {
    if ($Ctx.Fake) { return Test-Path -LiteralPath (Get-FakePath 'Processes' $Name) }
    [bool](Get-AppGroup $Name)
}

# V1 has no outside "quit" call: its own Quit puts back the taskbar, Windows' banners and animations.
# So the owner quits it from its tray icon, and this waits. True if it is gone.
function Wait-OwnerQuits([string]$Name, [string]$How, [int]$Seconds) {
    if (-not (Test-App $Name)) { return $true }
    if ($WhatIfPreference) { Write-Host "WhatIf: wait up to $Seconds s for you to quit $Name ($How)"; return $true }
    Write-Host "  Please quit $Name now: $How (waiting up to $Seconds s)"
    if ($Ctx.Fake) {
        $p = Get-FakePath 'Processes' $Name
        if ((Get-Content -LiteralPath $p -Raw | ConvertFrom-Json).QuitsWhenAsked) { Remove-Item -LiteralPath $p; return $true }
        return $false
    }
    $until = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $until) { if (-not (Test-App $Name)) { return $true }; Start-Sleep -Milliseconds 500 }
    -not (Test-App $Name)
}

# Ends an app: its quit signal (V2 shell) or window close first, then a hard stop after $Seconds.
# Returns 'none', 'closed' or 'killed'.
function Stop-App([string]$Name, [int]$Seconds = 10) {
    if (-not (Test-App $Name)) { return 'none' }
    $how = Invoke-Change "Stop $Name" {
        if ($Ctx.Fake) {
            $p = Get-FakePath 'Processes' $Name
            $hung = (Get-Content -LiteralPath $p -Raw | ConvertFrom-Json).Hung
            Remove-Item -LiteralPath $p
            if ($hung) { 'killed' } else { 'closed' }
            return
        }
        $original = @{}
        foreach ($item in (Get-AppGroup $Name)) {
            $original["$($item.Id)/$($item.StartTime.Ticks)"] = $true
        }
        if (-not $original.Count) { return 'none' }
        $exe = Join-Path $Ctx.V2Dir 'GlassV2.exe'
        if ($Name -eq 'GlassV2' -and (Test-Path -LiteralPath $exe)) {
            if (-not (Get-AppGroup $Name $original)) { return 'closed' }
            Start-Process -FilePath $exe -ArgumentList '--bar-preview', '--quit' -Wait -WindowStyle Hidden   # older builds' shell exit event
            if (-not (Get-AppGroup $Name $original)) { return 'closed' }
            Start-Process -FilePath $exe -ArgumentList '--shell', '--quit' -Wait -WindowStyle Hidden   # newer builds: the shell's own exit event
        } else {
            Get-AppGroup $Name $original | ForEach-Object { [void]$_.CloseMainWindow() }
        }
        $until = (Get-Date).AddSeconds($Seconds)
        while ((Test-App $Name) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 250 }
        $remaining = @(Get-AppGroup $Name $original)
        if ($remaining.Count) { $remaining | Stop-Process -Force; 'killed' } else { 'closed' }
    }
    if ($how) { $how } else { 'closed' }   # (-WhatIf: nothing ran)
}

# ---------- desktop repair (after a hard stop, and on every rollback) ----------

$Win32 = @'
using System; using System.Runtime.InteropServices;
public static class GlassSwitch {
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] struct APPBARDATA { public int cbSize; public IntPtr hWnd; public uint msg; public uint edge; public RECT rc; public IntPtr lParam; }
    [StructLayout(LayoutKind.Sequential)] struct MONITORINFO { public int cbSize; public RECT rc; public RECT work; public uint flags; }
    [DllImport("shell32.dll")] static extern IntPtr SHAppBarMessage(uint m, ref APPBARDATA d);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr after, string cls, string title);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h, uint flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr m, ref MONITORINFO i);
    static APPBARDATA Bar(IntPtr h) { var d = new APPBARDATA(); d.cbSize = Marshal.SizeOf(typeof(APPBARDATA)); d.hWnd = h; return d; }
    // Windows' taskbars shown again, and always-on-top again if V1 had made them auto-hide.
    public static void ShowTaskbars(bool undoAutoHide) {
        foreach (string cls in new[] { "Shell_TrayWnd", "Shell_SecondaryTrayWnd" })
            for (IntPtr h = FindWindowEx(IntPtr.Zero, IntPtr.Zero, cls, null); h != IntPtr.Zero; h = FindWindowEx(IntPtr.Zero, h, cls, null))
                ShowWindow(h, 8); // SW_SHOWNA
        if (!undoAutoHide) return;
        var d = Bar(FindWindowEx(IntPtr.Zero, IntPtr.Zero, "Shell_TrayWnd", null));
        d.lParam = (IntPtr)2; // ABS_ALWAYSONTOP
        SHAppBarMessage(10, ref d); // ABM_SETSTATE
    }
    // A throwaway app bar makes Explorer drop dead ones and recompute the work area (V1's own "nudge").
    public static void NudgeWorkArea(IntPtr h) {
        var d = Bar(h); d.msg = 0x8000 + 79;
        SHAppBarMessage(0, ref d); // ABM_NEW
        d.edge = 1; d.rc.R = 1; d.rc.B = 1;
        SHAppBarMessage(2, ref d); SHAppBarMessage(3, ref d); // QUERYPOS, SETPOS
        SHAppBarMessage(1, ref d); // ABM_REMOVE
    }
    // The window in front covers its whole monitor and is not the desktop or taskbar.
    public static bool FullscreenInFront() {
        IntPtr h = GetForegroundWindow(); RECT r;
        if (h == IntPtr.Zero || !GetWindowRect(h, out r)) return false;
        var s = new System.Text.StringBuilder(64); GetClassName(h, s, 64);
        string c = s.ToString();
        if (c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd") return false;
        var m = new MONITORINFO(); m.cbSize = Marshal.SizeOf(typeof(MONITORINFO));
        if (!GetMonitorInfo(MonitorFromWindow(h, 2), ref m)) return false;
        return r.L <= m.rc.L && r.T <= m.rc.T && r.R >= m.rc.R && r.B >= m.rc.B;
    }
}
'@
function Use-Win32 { if (-not ('GlassSwitch' -as [type])) { Add-Type -TypeDefinition $Win32 } }

function Get-Setting([string]$File, [string]$Key) {
    if (-not (Test-Path -LiteralPath $File)) { return '' }
    foreach ($line in [IO.File]::ReadAllLines($File)) {
        $i = $line.IndexOf('=')
        if ($i -gt 0 -and $line.Substring(0, $i).Trim() -eq $Key) { return $line.Substring($i + 1).Trim() }
    }
    ''
}

# A killed V1 leaves Windows' own banners off for the apps whose banners it showed (Notify.cs WindowsBanners).
# Only the apps V1 listed in banners_off, and only where the switch is still V1's "off" (0); a value you set stays.
# V1's file is left as it is: a V1 started later still knows its list.
function Restore-V1Banners {
    $apps = @((Get-Setting $Ctx.V1Settings 'banners_off') -split '\|' | Where-Object { $_ })
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings'
    $fake = if ($Ctx.Fake) { Join-Path $Ctx.Root 'Notifications.json' } else { '' }
    $notes = if ($fake -and (Test-Path -LiteralPath $fake)) { Get-Content -LiteralPath $fake -Raw | ConvertFrom-Json } else { $null }
    foreach ($app in $apps) {
        $value = if ($Ctx.Fake) {
            if ($notes -and $notes.PSObject.Properties[$app]) { $notes.$app } else { $null }
        } else {
            $p = Get-ItemProperty -LiteralPath "$key\$app" -Name ShowBanner -ErrorAction SilentlyContinue
            if ($p) { $p.ShowBanner } else { $null }
        }
        if ($null -eq $value -or $value -ne 0) { continue }
        Invoke-Change "Turn Windows' banners back on for $app (V1 had turned them off)" {
            if ($Ctx.Fake) { $notes.$app = $null; Write-Json $fake $notes; return }
            Remove-ItemProperty -LiteralPath "$key\$app" -Name ShowBanner
        }
    }
}

function Repair-Desktop {
    Restore-V1Banners
    $autoHide = (Get-Setting $Ctx.V1Settings 'taskbar_autohide_ours') -eq '1'
    Invoke-Change "Show Windows' taskbar$(if ($autoHide) { ' (and turn off the auto-hide V1 set)' }) and recompute the work area" {
        if ($Ctx.Fake) { Add-Content -LiteralPath (Join-Path $Ctx.Root 'desktop-log.txt') "taskbar shown, autohide undone=$autoHide, work area recomputed"; return }
        # A killed V2 shell: put back what its restore file lists (auto-hide, strip, banners, WindowFX).
        # It refuses while a V2 shell still runs, and does nothing without the file.
        $v2 = Join-Path $Ctx.V2Dir 'GlassV2.exe'
        if (Test-Path -LiteralPath $v2) { Start-Process -FilePath $v2 -ArgumentList '--restore' -Wait -WindowStyle Hidden }
        Use-Win32
        [GlassSwitch]::ShowTaskbars($autoHide)
        Add-Type -AssemblyName System.Windows.Forms
        $f = New-Object System.Windows.Forms.Form
        try { [GlassSwitch]::NudgeWorkArea($f.Handle) } finally { $f.Dispose() }
    }
    # What --restore could not unmute (the app is closed) only V2 can undo, and Windows keeps the mute.
    if (Test-Path -LiteralPath (Join-Path $Ctx.V2Data 'Settings\glass-v2-app-sound.txt')) {
        Write-Warning 'An app that V2 muted was closed, so it is still muted: open it, then unmute it in the Volume mixer (Settings > System > Sound).'
    }
}

# ---------- game safety ----------

# Why a switch must wait, or '' if it is safe. A pending power-mode give-back counts as a game.
function Get-GameReason {
    if ((Get-Setting $Ctx.V1Settings 'games_restore') -ne '') { return 'V1 still owes a power mode from a game (games_restore)' }
    if ((Get-Setting (Join-Path $Ctx.V2Data 'Games\glass-v2-settings.txt') 'games_restore') -ne '') { return 'V2 still owes a power mode from a game (games_restore)' }
    if ($Ctx.Fake) {
        $f = Join-Path $Ctx.Root 'foreground.txt'
        if ((Test-Path -LiteralPath $f) -and (Get-Content -LiteralPath $f -Raw).Trim() -eq 'fullscreen') { return 'a full-screen app or game is in front' }
        return ''
    }
    Use-Win32
    if ([GlassSwitch]::FullscreenInFront()) { return 'a full-screen app or game is in front' }
    ''
}

# ---------- switch state (the journal rollback reads) ----------

function Read-State {
    if (-not (Test-Path -LiteralPath $Ctx.State)) { return $null }
    Get-Content -LiteralPath $Ctx.State -Raw | ConvertFrom-Json
}
# The task's on/off before the switch, as recorded; $null if not recorded.
function Get-Was($State, [string]$Name) {
    if ($State -and $State.Tasks.PSObject.Properties[$Name]) { $State.Tasks.$Name } else { $null }
}
function Save-State($State) {
    if ($WhatIfPreference) { return }
    $State.Updated = (Get-Date).ToString('s')
    Write-Json $Ctx.State $State
}

# One step back to V1, from the state file if there is one. Safe to run again; works with V2 crashed or gone.
function Invoke-Rollback([switch]$Force) {
    $state = Read-State
    $why = Get-GameReason
    if ($why -and -not $Force) { throw "Not now: $why. Run again after the game, or with -Force in an emergency. Nothing was changed." }
    if (-not $state) { Write-Warning 'No switch-state.json: putting back the defaults (V1 tasks on, V2 tasks off).' }

    Write-Host 'Stopping V2'
    foreach ($app in $V2Apps) { [void](Stop-App $app) }
    Repair-Desktop

    Write-Host 'Task Scheduler back to how it was'
    foreach ($name in $V2Tasks) { $was = Get-Was $state $name; Set-TaskEnabled $name ([bool]($was -and $was.Enabled)) }
    foreach ($name in $V1Tasks) { $was = Get-Was $state $name; Set-TaskEnabled $name ([bool](-not $was -or $was.Enabled)) }

    $v1 = Join-Path $Ctx.V1Dir 'ModePicker.exe'
    if (-not (Test-Path -LiteralPath $v1)) {
        Write-Warning 'V1 is not installed: nothing to start. Windows'' own taskbar is back.'
    } else {
        Write-Host 'Starting V1'
        foreach ($name in $V1Tasks) {
            $app = $V1TaskApp[$name]
            if (Test-App $app) { continue }
            $t = Get-Task $name
            if ($t -and $t.Enabled) { Start-Task $name }
            elseif ($state -and $state.Stopped.PSObject.Properties[$app]) { Start-Exe $(if ($app -eq 'Glass') { Join-Path $Ctx.V1Dir 'Glass\Glass.exe' } else { $v1 }) }
        }
    }
    if ($state) {
        Invoke-Change 'Archive switch-state.json' {
            Move-Item -LiteralPath $Ctx.State -Destination ($Ctx.State -replace '\.json$', ".rolled-back-$((Get-Date).ToString('yyyyMMdd-HHmmss-fff')).json")
        }
    }
}
