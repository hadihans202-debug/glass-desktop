# Makes V2 the live desktop: V1 Glass and V1 ModePicker quit, their sign-in tasks off, V2's on, V2 started.
# Every change is written to switch-state.json (in the V2 install folder) BEFORE it is made, so rollback-to-v1.ps1
# puts back exactly what this changed, even if this script, V2 or the PC stops half-way.
# If V2 does not stay up after starting, this rolls back to V1 by itself.
#
#   .\switch-to-v2.ps1                    asks you to quit V1 Glass and V1 ModePicker from their tray icons, then switches
#   .\switch-to-v2.ps1 -Force             stops V1 without waiting for you (their Windows changes are then only partly put back)
#   .\switch-to-v2.ps1 -WithoutV1         allow switching when V1 is not installed (no way back to V1 then)
#   .\switch-to-v2.ps1 -Root <dir> ...    rehearse on a fake tree (see common.ps1);  -WhatIf  show the steps only
[CmdletBinding(SupportsShouldProcess)]
param([string]$Root, [switch]$Force, [switch]$WithoutV1, [int]$WaitSeconds = 120, [int]$UpSeconds = 15)
. (Join-Path $PSScriptRoot 'common.ps1')
$Ctx = New-Context $Root

# ---- checks: any refusal here changes nothing ----
$why = Get-GameReason
if ($why) { throw "Not now: $why. Run again after the game. Nothing was changed." }
$old = Read-State
if ($old) { throw "Already switched on $($old.Started) (switch-state.json is there). Run rollback-to-v1.ps1 first. Nothing was changed." }
if (-not (Test-Path -LiteralPath (Join-Path $Ctx.V2Dir 'GlassV2.exe')) -or -not (Get-Task $V2Glass)) {
    throw 'V2 is not installed: run install-v2.ps1 first. Nothing was changed.'
}
$v1 = (Test-Path -LiteralPath (Join-Path $Ctx.V1Dir 'ModePicker.exe')) -and (Get-Task 'Glass Desktop')
if (-not $v1 -and -not $WithoutV1) { throw 'V1 is not installed, so there would be no way back. Use -WithoutV1 to switch anyway. Nothing was changed.' }

# ---- journal first: what every task was before ----
$state = [pscustomobject]@{ Version = 1; Started = (Get-Date).ToString('s'); Updated = ''; Finished = $null; Tasks = [ordered]@{}; Stopped = [ordered]@{} }
foreach ($name in $V1Tasks + $V2Tasks) {
    $t = Get-Task $name
    if ($t) { $state.Tasks[$name] = [pscustomobject]@{ Enabled = [bool]$t.Enabled } }
}
Invoke-Change "Write $($Ctx.State)" { Save-State $state }

# ---- 1. V1 quits (ModePicker first: it restarts a Glass that dies) ----
Write-Host 'Stopping V1'
$how = @{ 'ModePicker' = 'tray icon > Quit mode picker'; 'Glass' = 'tray icon > Quit Glass, or Glass Settings > Quit Glass' }
$killed = $false
foreach ($app in $V1Apps) {
    if (-not (Test-App $app)) { continue }
    if (-not $Force -and -not (Wait-OwnerQuits $app $how[$app] $WaitSeconds)) {
        Write-Warning "$app is still running: putting V1 back as it was."
        Invoke-Rollback -Force
        throw "$app did not quit. Quit it ($($how[$app])) or use -Force, then run again. Nothing was switched."
    }
    $r = Stop-App $app
    if ($r -eq 'none') { $r = 'quit by owner' } else { $killed = $true }
    $state.Stopped[$app] = $r
    Save-State $state
}
if ($killed) {
    Repair-Desktop
    Write-Warning 'V1 was stopped without its own Quit: Windows'' banners and WindowFX effects it turned off stay off until V1 runs again (V1 keeps the list in its settings).'
}
Test-Fault 'die-after-v1-stop'

# ---- 2. Task Scheduler: V1 off, V2 on ----
foreach ($name in $V1Tasks) { Set-TaskEnabled $name $false }
Test-Fault 'die-after-v1-tasks'
foreach ($name in $V2Tasks) { Set-TaskEnabled $name $true }

# ---- 3. V2 starts (any preview copy is stopped first: it would hold V2's single-instance signal) ----
foreach ($app in $V2Apps) { [void](Stop-App $app) }
foreach ($name in $V2Tasks) { Start-Task $name }
if (-not $WhatIfPreference) {
    if (-not $Ctx.Fake) { Start-Sleep -Seconds $UpSeconds }
    if (-not (Test-App 'GlassV2')) {
        Write-Warning "Glass V2 did not stay up. Rolling back to V1."
        Invoke-Rollback -Force
        throw 'Switch failed: V2 exited right after starting. V1 is back. See %LOCALAPPDATA%\GlassV2\Logs\v2-errors.txt.'
    }
}
$state.Finished = (Get-Date).ToString('s')
Save-State $state
Write-Host 'Done: V2 is live. rollback-to-v1.ps1 goes back in one step.'
