# Rehearsal of the install/switch/rollback/uninstall scripts on fake trees only (-Root). Touches nothing real.
#   .\test-install.ps1 -Dir <empty scratch folder>
param([Parameter(Mandatory)][string]$Dir)
Set-StrictMode -Version 3
$ErrorActionPreference = 'Stop'
$Dir = [IO.Path]::GetFullPath($Dir)
$here = $PSScriptRoot
$script:fails = 0
$script:log = Join-Path $Dir 'rehearsal-log.txt'
New-Item -ItemType Directory -Force -Path $Dir | Out-Null
Set-Content -LiteralPath $log '' -Encoding UTF8

function Check([bool]$Ok, [string]$What) {
    if ($Ok) { Write-Host "  ok   $What" } else { Write-Host "  FAIL $What" -ForegroundColor Red; $script:fails++ }
}
# Exercise the process selector without enumerating or closing desktop apps.
& {
    . (Join-Path $here 'common.ps1')
    $Ctx = New-Context $Dir
    $exe = Join-Path $Ctx.V2Dir 'GlassV2.exe'
    # Limited sign-in permission, in memory only
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
    $actions = [pscustomobject]@{Count=1; First=[pscustomobject]@{Type=0; Path=$exe; Arguments='--shell'}}
    $actions | Add-Member ScriptMethod Item {param($i) if ($i -ne 1) {throw 'unexpected index'}; $this.First}
    $def = @{Principal=@{RunLevel=0; LogonType=3; UserId=$sid.Value}; Actions=$actions}
    $acl = "D:(A;ID;FA;;;SY)(A;;FR;;;$($sid.Value))"
    $next = Get-GlassTaskDacl $def $exe $acl $sid
    Check ($next -ne $acl -and (Get-GlassTaskDacl $def $exe $next $sid) -eq $next) 'limited sign-in grant is idempotent'
    function Mine([string]$Sddl) { @([Security.AccessControl.RawSecurityDescriptor]::new($Sddl).DiscretionaryAcl | Where-Object { $_.AceFlags -eq 'None' -and $_.SecurityIdentifier -eq $sid }) }
    $system = '(A;ID;FA;;;SY)'
    $read = (Mine $acl)[0].AccessMask
    $mask = (Mine $next)[0].AccessMask
    $added = Get-GlassTaskDacl $def $exe "D:$system" $sid
    Check ($next.StartsWith("D:$system") -and $mask -eq ($read -bor 0x12019f) -and ($mask -band 0xD0000) -eq 0 -and $added.Contains($system) -and @(Mine $added).Count -eq 1 -and (Mine $added)[0].AccessMask -eq 0x12019f -and (Get-GlassTaskDacl $def $exe $added $sid) -eq $added) 'sign-in grant adds only toggle rights and keeps other entries'
    function Refused($d, [string]$Sddl) { try { Get-GlassTaskDacl $d $exe $Sddl $sid | Out-Null; $false } catch { $true } }
    $bad = @(
        { $actions.First.Path = 'C:\other.exe' }, { $actions.First.Arguments = '--helper' }, { $actions.Count = 2 },
        { $def.Principal.LogonType = 5 }, { $def.Principal.UserId = 'S-1-5-18' }
    )
    $all = Refused $def ''
    foreach ($break in $bad) {
        . $break
        $all = (Refused $def $acl) -and $all
        $actions.First.Path = $exe; $actions.First.Arguments = '--shell'; $actions.Count = 1; $def.Principal.LogonType = 3; $def.Principal.UserId = $sid.Value
    }
    Check ($all -and -not (Refused $def $acl)) 'sign-in grant refuses anything but the limited V2 shell task'
    # A task the grant cannot handle must not fail the install or roll back an update.
    & {
        $Ctx.Fake = $false
        function Get-Task { $true }
        function Invoke-Change { throw 'Unexpected Glass task principal or actions' }
        $warned = @()
        $threw = $false
        try { Grant-GlassTaskToggle -WarningVariable warned -WarningAction SilentlyContinue } catch { $threw = $true }
        Check (-not $threw -and $warned.Count -eq 1) 'a refused sign-in grant only warns'
    }
    $def.Principal.RunLevel = 1
    $blocked = $false
    try { Get-GlassTaskDacl $def $exe $acl $sid | Out-Null } catch { $blocked = $true }
    Check $blocked 'elevated task cannot receive sign-in grant'
    $t = [datetime]::UtcNow
    $one = [pscustomobject]@{ Id=17; HasExited=$false; StartTime=$t; Path=$exe }
    $known = @{}
    $known["17/$($t.Ticks)"] = $true
    Assert-V2Group GlassV2 @($one) $known
    $other = [pscustomobject]@{ Id=21; HasExited=$false; StartTime=$t; Path=(Join-Path $Dir 'GlassV2.exe') }
    $blocked = $false
    try { Assert-V2Group GlassV2 @($one,$other) $null } catch { $blocked = $true }
    Check $blocked 'another checkout blocks shell shutdown'
    $one.StartTime = $t.AddSeconds(1)
    $blocked = $false
    try { Assert-V2Group GlassV2 @($one) $known } catch { $blocked = $true }
    Check $blocked 'a recycled process id blocks shutdown'
}
function Json($p) { Get-Content -LiteralPath $p -Raw | ConvertFrom-Json }
function Task($root, $name) {
    $p = Join-Path $root ('Tasks\' + ($name.Trim('\') -replace '\\', '_') + '.json')
    if (Test-Path -LiteralPath $p) { Json $p } else { $null }
}
function On($root, $name) { $t = Task $root $name; [bool]($t -and $t.Enabled) }
function Running($root, $app) { Test-Path -LiteralPath (Join-Path $root "Processes\$app.json") }
function Proc($root, $app, [bool]$quits = $true, [bool]$hung = $false) {
    New-Item -ItemType Directory -Force -Path (Join-Path $root 'Processes') | Out-Null
    [pscustomobject]@{ Hung = $hung; QuitsWhenAsked = $quits } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $root "Processes\$app.json") -Encoding UTF8
}
function V1Hash($root) {
    $d = Join-Path $root 'Program Files\G14 Tools\ModePicker'
    if (-not (Test-Path -LiteralPath $d)) { return '' }
    (Get-ChildItem -LiteralPath $d -Recurse -File | Sort-Object FullName | ForEach-Object { (Get-FileHash -LiteralPath $_.FullName).Hash + $_.Name }) -join ','
}
# Runs one script in its own PowerShell, as the owner would. Returns the exit code.
function Run([string]$Root, [string]$Script, [string[]]$More = @()) {
    Add-Content -LiteralPath $log "`r`n===== $Script $($More -join ' ')  [$(Split-Path $Root -Leaf)]"
    $ErrorActionPreference = 'Continue'   # (5.1: a child's error text on stderr would stop this script)
    $out = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $here $Script) -Root $Root @More 2>&1
    $code = $LASTEXITCODE
    Add-Content -LiteralPath $log (($out | ForEach-Object { "$_" }) -join "`r`n")
    Add-Content -LiteralPath $log "exit=$code"
    $code
}
function Fixture([string]$Name, [switch]$NoV1, [switch]$GlassAutostartOff) {
    $root = Join-Path $Dir $Name
    if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
    $mp = Join-Path $root 'Program Files\G14 Tools\ModePicker'
    New-Item -ItemType Directory -Force -Path (Join-Path $mp 'Glass'), (Join-Path $root 'Tasks') | Out-Null
    $charge = [pscustomobject]@{ Enabled = $true; Execute = 'GHelper.exe'; Arguments = 'charge'; RunLevel = 'Highest' }
    $charge | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $root 'Tasks\GHelperCharge.json') -Encoding UTF8
    if (-not $NoV1) {
        Set-Content -LiteralPath (Join-Path $mp 'ModePicker.exe') 'fake V1 ModePicker'
        Set-Content -LiteralPath (Join-Path $mp 'Glass\Glass.exe') 'fake V1 Glass'
        Set-Content -LiteralPath (Join-Path $mp 'Glass\glass-settings.txt') "dock=true`r`nquit=0`r`ntaskbar_autohide_ours=1`r`ngames_restore="
        foreach ($t in @(@('GHelper Mode Picker', 'ModePicker.exe', $true), @('Glass Desktop', 'Glass\Glass.exe', (-not $GlassAutostartOff)))) {
            [pscustomobject]@{ Enabled = $t[2]; Execute = (Join-Path $mp $t[1]); Arguments = ''; RunLevel = 'Highest' } | ConvertTo-Json |
                Set-Content -LiteralPath (Join-Path $root "Tasks\$($t[0]).json") -Encoding UTF8
        }
        Proc $root 'ModePicker'; Proc $root 'Glass'
    }
    $root
}

# Fake build output
$src = Join-Path $Dir 'build'
New-Item -ItemType Directory -Force -Path $src | Out-Null
foreach ($f in 'GlassV2.exe', 'ModePickerV2.exe', 'GlassV2Friday.exe', 'settings.rows') { Set-Content -LiteralPath (Join-Path $src $f) "fake $f" }
$install = @('-Source', $src, '-ModePicker', '-Helper')
$v2tasks = '\GlassV2\Glass V2', '\GlassV2\ModePicker V2', '\GlassV2\ModePicker Helper'

Write-Host 'A. install, switch, switch again (refused), rollback, switch again, rollback'
$r = Fixture 'main'
$v1 = V1Hash $r
Check ((Run $r 'install-v2.ps1' $install) -eq 0) 'install exits 0'
$d = Join-Path $r 'Program Files\G14 Tools\GlassV2'
Check ((Test-Path "$d\GlassV2.exe") -and (Test-Path "$d\ModePickerV2.exe") -and (Test-Path "$d\GlassV2Friday.exe") -and (Test-Path "$d\GlassV2Extra.rows")) 'exes + FRIDAY rows copied (rows renamed GlassV2Extra.rows)'
Check (@($v2tasks | Where-Object { Task $r $_ }).Count -eq 3 -and -not (@($v2tasks | Where-Object { On $r $_ }))) 'three V2 tasks created, all disabled'
Check ((Task $r '\GlassV2\Glass V2').Arguments -eq '--shell' -and (Task $r '\GlassV2\Glass V2').RunLevel -eq 'Limited') 'Glass V2 task: --shell, not admin'
Check ((On $r 'Glass Desktop') -and (Running $r 'Glass') -and (V1Hash $r) -eq $v1) 'V1 untouched by install'
Check ((Run $r 'install-v2.ps1' $install) -eq 0 -and (Test-Path "$d\GlassV2.previous.exe")) 'reinstall keeps the old exe as .previous'
Check ((Run $r 'switch-to-v2.ps1') -eq 0) 'switch exits 0'
$s = Json "$d\switch-state.json"
Check ($s.Finished -and $s.Tasks.'Glass Desktop'.Enabled -and -not $s.Tasks.'\GlassV2\Glass V2'.Enabled -and $s.Stopped.Glass -eq 'quit by owner') 'state file: prior task states + how V1 stopped'
Check (-not (Running $r 'Glass') -and -not (Running $r 'ModePicker') -and -not (On $r 'Glass Desktop') -and -not (On $r 'GHelper Mode Picker')) 'V1 stopped, V1 tasks off'
Check ((Running $r 'GlassV2') -and (Running $r 'ModePickerV2') -and (On $r '\GlassV2\Glass V2') -and (On $r '\GlassV2\ModePicker Helper')) 'V2 tasks on, V2 running'
Check ((On $r 'GHelperCharge') -and (V1Hash $r) -eq $v1) 'unrelated task and V1 files untouched'
Check ((Run $r 'switch-to-v2.ps1') -ne 0 -and (Running $r 'GlassV2')) 'second switch refused, V2 still up'
Check ((Run $r 'install-v2.ps1' $install) -ne 0) 'install refused while V2 runs'
Check ((Run $r 'uninstall-v2.ps1') -ne 0 -and (Test-Path "$d\GlassV2.exe")) 'uninstall refused while switched'
Check ((Run $r 'rollback-to-v1.ps1') -eq 0) 'rollback exits 0'
Check ((Running $r 'Glass') -and (Running $r 'ModePicker') -and (On $r 'Glass Desktop') -and (On $r 'GHelper Mode Picker')) 'V1 running, V1 tasks on'
Check (-not (Running $r 'GlassV2') -and -not (@($v2tasks | Where-Object { On $r $_ })) -and -not (Test-Path "$d\switch-state.json")) 'V2 stopped, V2 tasks off, state archived'
Check ((Get-Content (Join-Path $r 'desktop-log.txt') -Raw) -match 'autohide undone=True') 'rollback put back the taskbar and work area'
Check ((Run $r 'rollback-to-v1.ps1') -eq 0 -and (Running $r 'Glass')) 'second rollback is harmless (defaults, V1 stays up)'
Check ((Run $r 'switch-to-v2.ps1') -eq 0 -and (Running $r 'GlassV2')) 'switch again works'
Check ((Run $r 'rollback-to-v1.ps1') -eq 0 -and (Running $r 'Glass') -and (V1Hash $r) -eq $v1) 'rollback again works, V1 files unchanged through it all'

Write-Host 'B. game running / power mode owed: switch and rollback refuse, nothing changes'
Set-Content (Join-Path $r 'foreground.txt') 'fullscreen'
Check ((Run $r 'switch-to-v2.ps1') -ne 0 -and (Running $r 'Glass') -and (On $r 'Glass Desktop') -and -not (Test-Path "$d\switch-state.json")) 'switch refused with a full-screen game in front'
Remove-Item (Join-Path $r 'foreground.txt')
$gs = Join-Path $r 'LocalAppData\GlassV2\Games'
New-Item -ItemType Directory -Force -Path $gs | Out-Null
Set-Content "$gs\glass-v2-settings.txt" 'games_restore=steam%3A1,2,1'
Check ((Run $r 'switch-to-v2.ps1') -ne 0 -and (Running $r 'Glass')) 'switch refused while V2 owes a power mode'
Remove-Item "$gs\glass-v2-settings.txt"
Check ((Run $r 'switch-to-v2.ps1') -eq 0) '(switch for the next check)'
Set-Content (Join-Path $r 'foreground.txt') 'fullscreen'
Check ((Run $r 'rollback-to-v1.ps1') -ne 0 -and (Running $r 'GlassV2')) 'rollback refused during a game'
Check ((Run $r 'rollback-to-v1.ps1' @('-Force')) -eq 0 -and (Running $r 'Glass')) 'rollback -Force works during a game'
Remove-Item (Join-Path $r 'foreground.txt')

Write-Host 'C. V2 crashes right after the switch starts it: switch rolls back by itself'
New-Item -ItemType Directory -Force -Path (Join-Path $r 'Faults') | Out-Null
Set-Content (Join-Path $r 'Faults\crash-GlassV2') ''
Check ((Run $r 'switch-to-v2.ps1') -ne 0) 'switch reports failure'
Check ((Running $r 'Glass') -and (Running $r 'ModePicker') -and (On $r 'Glass Desktop') -and -not (On $r '\GlassV2\Glass V2') -and -not (Running $r 'ModePickerV2') -and -not (Test-Path "$d\switch-state.json")) 'V1 back, V2 tasks off, nothing of V2 left running'
Remove-Item (Join-Path $r 'Faults\crash-GlassV2')

Write-Host 'D. V2 crashes later (process gone): rollback still exact'
Check ((Run $r 'switch-to-v2.ps1') -eq 0) '(switch)'
Remove-Item (Join-Path $r 'Processes\GlassV2.json')
Check ((Run $r 'rollback-to-v1.ps1') -eq 0 -and (Running $r 'Glass') -and (On $r 'GHelper Mode Picker') -and -not (On $r '\GlassV2\Glass V2')) 'rollback after a V2 crash'

Write-Host 'E. the switch script itself dies half-way (after V1 tasks were turned off)'
Set-Content (Join-Path $r 'Faults\die-after-v1-tasks') ''
Check ((Run $r 'switch-to-v2.ps1') -ne 0 -and -not (On $r 'Glass Desktop') -and -not (Json "$d\switch-state.json").Finished) 'left half-way, journal unfinished'
Remove-Item (Join-Path $r 'Faults\die-after-v1-tasks')
Check ((Run $r 'switch-to-v2.ps1') -ne 0) 'a new switch refuses until rollback'
Check ((Run $r 'rollback-to-v1.ps1') -eq 0 -and (On $r 'Glass Desktop') -and (On $r 'GHelper Mode Picker') -and (Running $r 'Glass') -and (Running $r 'ModePicker')) 'rollback from the journal puts V1 back exactly'

Write-Host 'F. V1 does not quit when asked'
Proc $r 'Glass' $false
Check ((Run $r 'switch-to-v2.ps1') -ne 0 -and (Running $r 'Glass') -and (Running $r 'ModePicker') -and (On $r 'Glass Desktop') -and -not (Test-Path "$d\switch-state.json")) 'refused, ModePicker restarted, nothing switched'
Proc $r 'Glass' $false $true
Remove-Item (Join-Path $r 'desktop-log.txt')
Check ((Run $r 'switch-to-v2.ps1' @('-Force')) -eq 0 -and (Json "$d\switch-state.json").Stopped.Glass -eq 'killed' -and (Test-Path (Join-Path $r 'desktop-log.txt'))) '-Force: hung V1 killed, desktop repaired, recorded'
Check ((Run $r 'rollback-to-v1.ps1') -eq 0 -and (Running $r 'Glass')) 'rollback after -Force'

Write-Host 'F2. V1 killed with Windows'' banners off: only the ones V1 turned off come back on'
$v1s = Join-Path $r 'Program Files\G14 Tools\ModePicker\Glass\glass-settings.txt'
$keep = Get-Content -LiteralPath $v1s -Raw
Add-Content -LiteralPath $v1s "`r`nbanners_off=App.Chat|App.Mail|App.Gone"
[pscustomobject]@{ 'App.Chat' = 0; 'App.Mail' = 1; 'App.Mine' = 0 } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $r 'Notifications.json') -Encoding UTF8
Proc $r 'Glass' $false $true
Check ((Run $r 'switch-to-v2.ps1' @('-Force')) -eq 0) '(switch -Force: hung V1 killed)'
$n = Json (Join-Path $r 'Notifications.json')
Check ($null -eq $n.'App.Chat' -and $n.'App.Mail' -eq 1 -and $n.'App.Mine' -eq 0) 'V1''s "off" undone; a switch you set, or one V1 never listed, kept'
Check ((Run $r 'rollback-to-v1.ps1') -eq 0 -and (Running $r 'Glass')) '(rollback)'
Set-Content -LiteralPath $v1s $keep -NoNewline
Remove-Item (Join-Path $r 'Notifications.json')

Write-Host 'G. V1 Glass ran with its sign-in task off: rollback keeps the task off but starts Glass'
$g = Fixture 'autostart-off' -GlassAutostartOff
Check ((Run $g 'install-v2.ps1' @('-Source', $src)) -eq 0 -and (Run $g 'switch-to-v2.ps1') -eq 0) 'install (Glass only, no ModePicker V2) + switch'
Check (-not (Task $g '\GlassV2\ModePicker V2') -and -not (Running $g 'ModePickerV2')) 'no ModePicker V2 task without -ModePicker'
Check ((Run $g 'rollback-to-v1.ps1') -eq 0 -and -not (On $g 'Glass Desktop') -and (Running $g 'Glass') -and (On $g 'GHelper Mode Picker')) 'task stays off, Glass running again'

Write-Host 'H. V1 missing'
$m = Fixture 'no-v1' -NoV1
Check ((Run $m 'install-v2.ps1' @('-Source', $src, '-NoFriday')) -eq 0 -and -not (Test-Path (Join-Path $m 'Program Files\G14 Tools\GlassV2\GlassV2Friday.exe'))) 'install works, -NoFriday skips FRIDAY'
Check ((Run $m 'switch-to-v2.ps1') -ne 0 -and -not (Running $m 'GlassV2')) 'switch refused: no way back'
Check ((Run $m 'switch-to-v2.ps1' @('-WithoutV1')) -eq 0 -and (Running $m 'GlassV2')) 'switch -WithoutV1 works'
Check ((Run $m 'rollback-to-v1.ps1') -eq 0 -and -not (Running $m 'GlassV2') -and -not (On $m '\GlassV2\Glass V2')) 'rollback stops V2, warns that V1 is missing'

Write-Host 'I. -WhatIf changes nothing; uninstall'
$before = (Get-ChildItem -LiteralPath $r -Recurse -File | ForEach-Object { $_.FullName + (Get-FileHash -LiteralPath $_.FullName).Hash }) -join ','
Check ((Run $r 'switch-to-v2.ps1' @('-WhatIf')) -eq 0) 'switch -WhatIf exits 0'
Check ((Run $r 'uninstall-v2.ps1' @('-WhatIf')) -eq 0) 'uninstall -WhatIf exits 0'
$after = (Get-ChildItem -LiteralPath $r -Recurse -File | Where-Object { $_.Name -ne 'rehearsal-log.txt' } | ForEach-Object { $_.FullName + (Get-FileHash -LiteralPath $_.FullName).Hash }) -join ','
Check ($before -eq $after) 'no file changed by -WhatIf'
Check ((Run $r 'uninstall-v2.ps1') -eq 0 -and -not (Test-Path $d) -and -not (Task $r '\GlassV2\Glass V2') -and (Test-Path (Join-Path $r 'RecycleBin')) -and (Test-Path (Join-Path $r 'LocalAppData\GlassV2'))) 'uninstall: tasks gone, folder recycled, V2 data kept'
Check ((On $r 'Glass Desktop') -and (Running $r 'Glass') -and (V1Hash $r) -eq $v1) 'V1 untouched by uninstall'

Write-Host 'J. update-v2: stage, swap while V2 runs, one-step rollback, refusals, failures put back'
$u = Fixture 'update'
Check ((Run $u 'install-v2.ps1' $install) -eq 0 -and (Run $u 'switch-to-v2.ps1') -eq 0) '(install + switch)'
$ud = Join-Path $u 'Program Files\G14 Tools\GlassV2'
Check ((Test-Path "$ud\install\update-v2.ps1") -and (Test-Path "$ud\install\common.ps1")) 'install puts the updater beside V2 (Settings > About > Install now)'
function Build2([string]$Tag) {
    $b = Join-Path $Dir "build-$Tag"
    New-Item -ItemType Directory -Force -Path $b | Out-Null
    foreach ($f in 'GlassV2.exe', 'ModePickerV2.exe', 'GlassV2Friday.exe', 'settings.rows') { Set-Content -LiteralPath (Join-Path $b $f) "$Tag $f" }
    $b
}
function Body($p) { if (Test-Path -LiteralPath $p) { (Get-Content -LiteralPath $p -Raw).Trim() } else { '' } }
function Leftovers { @(Get-ChildItem -LiteralPath $ud -File | Where-Object { $_.Name -like '*.new' -or $_.Name -like '*.swap-*' }).Count }
$b2 = Build2 'new'
$before = (Get-ChildItem -LiteralPath $u -Recurse -File | ForEach-Object { $_.FullName + (Get-FileHash -LiteralPath $_.FullName).Hash }) -join ','
Check ((Run $u 'update-v2.ps1' @('-Source', $b2, '-WhatIf')) -eq 0) 'update -WhatIf exits 0'
$after = (Get-ChildItem -LiteralPath $u -Recurse -File | Where-Object { $_.Name -ne 'rehearsal-log.txt' } | ForEach-Object { $_.FullName + (Get-FileHash -LiteralPath $_.FullName).Hash }) -join ','
Check ($before -eq $after) 'update -WhatIf changes no file'
Check ((Run $u 'update-v2.ps1' @('-Source', $b2, '-StageOnly')) -eq 0 -and (Body "$ud\GlassV2.exe.new") -eq 'new GlassV2.exe' -and (Body "$ud\GlassV2.exe") -eq 'fake GlassV2.exe' -and (Running $u 'GlassV2')) '-StageOnly: new build beside the old, V2 left running'
Check ((Run $u 'update-v2.ps1' @('-Apply')) -eq 0) '-Apply exits 0'
Check ((Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe' -and (Body "$ud\GlassV2.previous.exe") -eq 'fake GlassV2.exe' -and (Body "$ud\ModePickerV2.exe") -eq 'new ModePickerV2.exe' -and (Body "$ud\GlassV2Extra.rows") -eq 'new settings.rows' -and (Leftovers) -eq 0) 'every installed file swapped, old kept as .previous, nothing left over'
Check ((Running $u 'GlassV2') -and (Running $u 'ModePickerV2') -and (On $u '\GlassV2\Glass V2') -and -not (On $u 'Glass Desktop') -and (Running $u 'Glass') -eq $false) 'V2 started again from its tasks; no task changed; V1 still off'
Check ((Run $u 'update-v2.ps1' @('-Rollback')) -eq 0 -and (Body "$ud\GlassV2.exe") -eq 'fake GlassV2.exe' -and (Body "$ud\GlassV2.previous.exe") -eq 'new GlassV2.exe' -and (Running $u 'GlassV2')) '-Rollback: previous build back in one step, V2 up'
Check ((Run $u 'update-v2.ps1' @('-Rollback')) -eq 0 -and (Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe' -and (Leftovers) -eq 0) '-Rollback again undoes it'
Check ((Run $u 'update-v2.ps1' @('-Apply')) -eq 0 -and (Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe') '-Apply with nothing staged changes nothing'
$b3 = Build2 'newer'
Set-Content (Join-Path $u 'foreground.txt') 'fullscreen'
Check ((Run $u 'update-v2.ps1' @('-Source', $b3)) -ne 0 -and (Body "$ud\GlassV2.exe.new") -eq 'newer GlassV2.exe' -and (Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe' -and (Running $u 'GlassV2')) 'refused during a game: staged only, V2 left running'
Remove-Item (Join-Path $u 'foreground.txt')
New-Item -ItemType Directory -Force -Path (Join-Path $u 'Faults') | Out-Null
Set-Content (Join-Path $u 'Faults\swap-fail') ''
Check ((Run $u 'update-v2.ps1' @('-Apply')) -ne 0 -and (Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe' -and (Body "$ud\GlassV2.previous.exe") -eq 'fake GlassV2.exe' -and (Body "$ud\GlassV2.exe.new") -eq 'newer GlassV2.exe' -and (Body "$ud\ModePickerV2.exe") -eq 'new ModePickerV2.exe') 'a swap failing half-way puts every file back (staged build kept)'
Check ((Running $u 'GlassV2') -and (Running $u 'ModePickerV2') -and @(Get-ChildItem -LiteralPath $ud -File | Where-Object { $_.Name -like '*.swap-*' }).Count -eq 0) 'and V2 runs the old build again'
Remove-Item (Join-Path $u 'Faults\swap-fail')
foreach ($fault in 'restart-fail','crash-ModePickerV2') {
    Set-Content (Join-Path $u "Faults\$fault") ''
    Check ((Run $u 'update-v2.ps1' @('-Source', $b3)) -ne 0) "$fault rejects the candidate"
    foreach ($app in 'GlassV2','ModePickerV2') {
        Check ((Body "$ud\$app.exe") -eq "new $app.exe" -and (Body "$ud\$app.previous.exe") -eq "fake $app.exe" -and (Body "$ud\$app.failed.exe") -eq "newer $app.exe") "$fault restores $app and keeps its prior rollback"
    }
    Check ((Leftovers) -eq 0 -and (Running $u 'GlassV2')) "$fault restarts Glass without leaving staged files"
    Remove-Item (Join-Path $u "Faults\$fault")
    Proc $u 'ModePickerV2'
}
Set-Content (Join-Path $u 'Faults\restart-fail') ''
Check ((Run $u 'update-v2.ps1' @('-Rollback')) -ne 0 -and (Running $u 'ModePickerV2') -and (Running $u 'GlassV2') -and (Leftovers) -eq 0 -and (Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe' -and (Body "$ud\ModePickerV2.previous.exe") -eq 'fake ModePickerV2.exe') 'failed rollback exchanges the original pair back'
Remove-Item (Join-Path $u 'Faults\restart-fail')
Check ((Run $u 'update-v2.ps1' @('-Source', $b3, '-StageOnly')) -eq 0) 'restage for Glass crash'
Set-Content (Join-Path $u 'Faults\crash-GlassV2') ''
Check ((Run $u 'update-v2.ps1' @('-Apply')) -ne 0 -and (Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe' -and (Body "$ud\GlassV2.failed.exe") -eq 'newer GlassV2.exe' -and (Body "$ud\ModePickerV2.exe") -eq 'new ModePickerV2.exe' -and (Leftovers) -eq 0) 'a build that dies at start goes back by itself (kept as .failed)'
Remove-Item (Join-Path $u 'Faults\crash-GlassV2')
# A full stage followed by a pair-only stage leaves extra .new and
# .previous files on disk. Neither belongs to the new rollback boundary.
$pairOnly = Build2 'partial'
Remove-Item -LiteralPath (Join-Path $pairOnly 'settings.rows')
Check ((Run $u 'update-v2.ps1' @('-Source',$b3,'-StageOnly')) -eq 0 -and (Run $u 'update-v2.ps1' @('-Source',$pairOnly,'-StageOnly')) -eq 0) 'supersede a full stage with a smaller one'
Check ((Run $u 'update-v2.ps1' @('-Apply')) -eq 0 -and (Body "$ud\GlassV2.exe") -eq 'partial GlassV2.exe' -and (Body "$ud\GlassV2Extra.rows") -eq 'new settings.rows') 'later Apply ignores optional payloads left by an older stage'
Check ((Run $u 'update-v2.ps1' @('-Rollback')) -eq 0 -and (Body "$ud\GlassV2.exe") -eq 'new GlassV2.exe' -and (Body "$ud\GlassV2Extra.rows") -eq 'new settings.rows') 'rollback only reverses members of the last successful exchange'
Check ((Run $u 'update-v2.ps1' @('-Source',$pairOnly)) -eq 0 -and (Body "$ud\GlassV2Extra.rows") -eq 'new settings.rows') 'immediate apply also ignores stale optional payloads'
Check ((Run $u 'rollback-to-v1.ps1') -eq 0 -and (Running $u 'Glass') -and -not (Running $u 'GlassV2')) 'rollback to V1 still works after updates'

Write-Host ''
if ($fails) { Write-Host "$fails check(s) FAILED. Log: $log" -ForegroundColor Red; exit 1 }
Write-Host "All checks passed. Log: $log"
