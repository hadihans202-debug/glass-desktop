# Installs Glass V2 next to V1 without touching V1. Its sign-in tasks are created DISABLED: V1 stays the live desktop
# until switch-to-v2.ps1. Run again to update V2 (the tasks keep their on/off state; V2 must not be running);
# update-v2.ps1 updates a running V2 instead (stops it, swaps, starts it again).
#
#   .\install-v2.ps1                      release build, then install Glass V2 (+ FRIDAY if built)
#   .\install-v2.ps1 -ModePicker          also ModePicker V2;  -Helper  also its admin helper task
#   .\install-v2.ps1 -Source <dir>        skip the build: take GlassV2.exe (ModePickerV2.exe, GlassV2Friday.exe, settings.rows) from <dir>
#   .\install-v2.ps1 -Root <dir> ...      rehearse on a fake tree (see common.ps1);  -WhatIf  show the steps only
[CmdletBinding(SupportsShouldProcess)]
param([string]$Root, [string]$Source, [switch]$ModePicker, [switch]$Helper, [switch]$NoFriday)
. (Join-Path $PSScriptRoot 'common.ps1')
$Ctx = New-Context $Root

if ((Test-App 'GlassV2') -or (Test-App 'ModePickerV2')) { throw 'V2 is running: run rollback-to-v1.ps1 (or quit the V2 preview) first. Nothing was changed.' }
if ($Helper -and -not $ModePicker) { throw '-Helper needs -ModePicker.' }

# 1. Build (release), into a staging folder
if (-not $Source) { $Source = Invoke-Build -ModePicker:$ModePicker -NoFriday:$NoFriday }

# 2. Files: name in the source folder -> name in the install folder. Replaced exes are kept as *.previous.exe.
$files = [ordered]@{}
foreach ($name in $Payload.Keys) {
    if ($name -eq 'ModePickerV2.exe' -and -not $ModePicker) { continue }
    if ($name -in 'GlassV2Friday.exe', 'settings.rows' -and ($NoFriday -or -not (Test-Path -LiteralPath (Join-Path $Source 'GlassV2Friday.exe')))) { continue }
    $files[$name] = $Payload[$name]
}
foreach ($name in $files.Keys) {
    if (-not $WhatIfPreference -and -not (Test-Path -LiteralPath (Join-Path $Source $name))) { throw "Missing $name in $Source. Nothing was installed." }
}
Write-Host "Installing to $($Ctx.V2Dir)"
Invoke-Change "Create $($Ctx.V2Dir) and V2's own data folder $($Ctx.V2Data)\Logs" {
    New-Item -ItemType Directory -Force -Path $Ctx.V2Dir, (Join-Path $Ctx.V2Data 'Logs') | Out-Null
}
foreach ($name in $files.Keys) {
    $to = Join-Path $Ctx.V2Dir $files[$name]
    Invoke-Change "Copy $name -> $($files[$name])" {
        if ($to -like '*.exe' -and (Test-Path -LiteralPath $to)) { Copy-Item -LiteralPath $to -Destination ($to -replace '\.exe$', '.previous.exe') -Force }
        Copy-Item -LiteralPath (Join-Path $Source $name) -Destination $to -Force
    }
}
# The updater, for Settings > About > "Install now" (update-v2.ps1 -Apply, run as admin).
Invoke-Change "Copy update-v2.ps1 + common.ps1 -> install\" {
    New-Item -ItemType Directory -Force -Path (Join-Path $Ctx.V2Dir 'install') | Out-Null
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'update-v2.ps1'), (Join-Path $PSScriptRoot 'common.ps1') -Destination (Join-Path $Ctx.V2Dir 'install') -Force
}
Test-Fault 'die-after-copy'

# 3. Sign-in tasks, created disabled. V2 runs as you (not admin): it writes its logs into its working folder.
$logs = Join-Path $Ctx.V2Data 'Logs'
Set-Task $V2Glass (Join-Path $Ctx.V2Dir 'GlassV2.exe') '--shell' 'Limited' $logs
Grant-GlassTaskToggle
if ($ModePicker) { Set-Task $V2Picker (Join-Path $Ctx.V2Dir 'ModePickerV2.exe') '' 'Limited' $logs }
if ($Helper) { Set-Task $V2Helper (Join-Path $Ctx.V2Dir 'ModePickerV2.exe') '--helper' 'Highest' $logs }

Write-Host 'Done. V1 is untouched and still starts at sign-in. Next: switch-to-v2.ps1 when you are ready.'
