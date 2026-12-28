# Updates an installed Glass V2 in place, the way V1's silent updater does. The new build goes beside the old one
# as <name>.new; then, with V2 stopped (never while a game runs), each old file becomes <name>.previous.<ext> and the
# new one takes its place, and V2 starts again as it was (sign-in tasks keep their on/off state; the two on-screen
# tasks are set to normal priority if an older install left them below normal). If a restarted app fails,
# the previous build goes back by itself (the broken one is kept as <name>.failed.<ext>).
#
#   .\update-v2.ps1                       release build, stage, swap, restart
#   .\update-v2.ps1 -Source <dir>         take the new files from <dir> (GlassV2.exe, ModePickerV2.exe, ...) instead of building
#   .\update-v2.ps1 -StageOnly            only put the new build beside the old (Settings > About then offers "Install now")
#   .\update-v2.ps1 -Apply                only swap in what is staged (what "Install now" runs, as admin)
#   .\update-v2.ps1 -Rollback             one step back: the *.previous builds and the current ones change places
#   .\update-v2.ps1 -Force                swap even with a full-screen app in front (emergency)
#   .\update-v2.ps1 -Root <dir> ...       rehearse on a fake tree (see common.ps1);  -WhatIf  show the steps only
[CmdletBinding(SupportsShouldProcess)]
param([string]$Root, [string]$Source, [switch]$StageOnly, [switch]$Apply, [switch]$Rollback, [switch]$VerifyOnly, [switch]$Force, [int]$UpSeconds = 15)
. (Join-Path $PSScriptRoot 'common.ps1')
if ($VerifyOnly) { $WhatIfPreference = $true }
$Ctx = New-Context $Root

if (@($StageOnly, $Apply, $Rollback | Where-Object { $_ }).Count -gt 1) { throw 'Use only one of -StageOnly, -Apply, -Rollback. Nothing was changed.' }
if (-not (Test-Path -LiteralPath (Join-Path $Ctx.V2Dir 'GlassV2.exe'))) { throw 'V2 is not installed: run install-v2.ps1 first. Nothing was changed.' }

function Get-Previous([string]$Path, [string]$Kind = 'previous') { $Path -replace '(\.[^.\\]+)$', ".$Kind`$1" }

# exe -> its new place as $Old, $Incoming -> exe. A running exe can be renamed, just not overwritten (V1 Updater.Swap).
# On a failure part-way everything is put back and the error rethrown. The older $Old is only parked: Complete-Swap
# deletes it once every file is in, Undo-Swap puts it back.
function Invoke-Swap([string]$File, [string]$Incoming, [string]$Old) {
    $tag = '.swap-' + [guid]::NewGuid().ToString('N')
    $s = [pscustomobject]@{ File = $File; Incoming = $Incoming; Old = $Old; Running = $File + $tag; Older = $Old + $tag }
    Move-Item -LiteralPath $File -Destination $s.Running
    try {
        Move-Item -LiteralPath $Incoming -Destination $File
        if (Test-Path -LiteralPath $Old) { Move-Item -LiteralPath $Old -Destination $s.Older }
        Move-Item -LiteralPath $s.Running -Destination $Old
    } catch {
        if ((Test-Path -LiteralPath $s.Running) -and (Test-Path -LiteralPath $File)) { Move-Item -LiteralPath $File -Destination $Incoming }
        if (Test-Path -LiteralPath $s.Running) { Move-Item -LiteralPath $s.Running -Destination $File }
        if (Test-Path -LiteralPath $s.Older) { Move-Item -LiteralPath $s.Older -Destination $Old }
        throw
    }
    $s
}
function Undo-Swap($s) {
    if ($s.Incoming -eq $s.Old) { [void](Invoke-Swap $s.File $s.Old $s.Old); return }   # a -Rollback exchange: exchange again
    Move-Item -LiteralPath $s.File -Destination $s.Incoming
    Move-Item -LiteralPath $s.Old -Destination $s.File
    if (Test-Path -LiteralPath $s.Older) { Move-Item -LiteralPath $s.Older -Destination $s.Old }
}
function Complete-Swap($s) { if (Test-Path -LiteralPath $s.Older) { Remove-Item -LiteralPath $s.Older -Force } }

# The V2 apps that were running start again the way they normally start: from their sign-in task.
function Start-V2([string[]]$Apps, [switch]$Candidate) {
    if ('GlassV2' -in $Apps) {
        $t = Get-Task $V2Glass
        if ($t -and $t.Enabled) { Start-Task $V2Glass } else { Write-Warning 'Glass V2 ran without its sign-in task (a preview): start it again yourself.' }
    }
    if ($Candidate) { Test-Fault 'restart-fail' }
    if ('ModePickerV2' -in $Apps) {
        $t = Get-Task $V2Picker
        if ($t -and $t.Enabled) { Start-Task $V2Picker } else { Start-Exe (Join-Path $Ctx.V2Dir 'ModePickerV2.exe') }
        Start-Task $V2Helper
    }
}
# A helper, HUD or Settings process has the same image name as the main app.
# Check the installed image and the sign-in arguments, without logging command lines.
function Assert-Started([string[]]$Apps) {
    if (-not $Ctx.Fake) { Start-Sleep -Seconds $UpSeconds }
    foreach ($app in 'GlassV2','ModePickerV2') {
        if ($app -notin $Apps) { continue }
        if ($Ctx.Fake) {
            if (Test-App $app) { continue }
        } else {
            $exe = Join-Path $Ctx.V2Dir "$app.exe"
            $suffix = if ($app -eq 'GlassV2') { '\s+"?--shell"?' } else { '' }
            $command = '^\s*"?'+ [regex]::Escape($exe) + '"?' + $suffix + '\s*$'
            if (Get-CimInstance Win32_Process -Filter "Name='$app.exe'" -Property ExecutablePath,CommandLine |
                Where-Object { $_.ExecutablePath -eq $exe -and $_.CommandLine -match $command }) { continue }
        }
        throw "$app did not stay up."
    }
}

function Stop-V2 {
    $was = @($V2Apps | Where-Object { Test-App $_ })
    $killed = $false
    foreach ($app in $was) { if ((Stop-App $app) -eq 'killed' -and $app -eq 'GlassV2') { $killed = $true } }
    if ($killed) { Repair-Desktop }
    , $was
}

# A local fingerprint groups the two executables from one completed stage.
# This detects corruption or a mixed rollback, not the identity of a publisher.
$paired = -not $Ctx.Fake -and (Test-Path -LiteralPath (Join-Path $Ctx.V2Dir 'ModePickerV2.exe'))
$manifest = Join-Path $Ctx.V2Dir 'pair.sha256'
function Get-PairStamp([string]$Directory, [string]$Slot) {
    $Directory = (Resolve-Path -LiteralPath $Directory).Path
    $hashes = foreach ($stem in 'GlassV2','ModePickerV2') {
        $bin = Join-Path $Directory ($stem + $Slot)
        $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($bin))
        try {
            if ($reader.ReadUInt16() -ne 0x5a4d) { throw 'Not a Windows executable' }
            $reader.BaseStream.Position = 60
            $reader.BaseStream.Position = $reader.ReadUInt32()
            if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) { throw 'Expected x64 applications' }
            $reader.BaseStream.Position += 16
            if (($reader.ReadUInt16() -band 0x2002) -ne 2 -or $reader.ReadUInt16() -ne 0x20b) { throw 'Invalid application header' }
            $reader.BaseStream.Position = 0
            (Get-FileHash -InputStream $reader.BaseStream -Algorithm SHA256).Hash
        } finally { $reader.Dispose() }
    }
    $hashes -join ':'
}
function Assert-Pair([string]$Slot, [string]$Record) {
    $actual = Get-PairStamp $Ctx.V2Dir $Slot
    if (-not (Test-Path -LiteralPath $Record) -or [IO.File]::ReadAllText($Record).Trim() -cne $actual) {
        throw 'Missing or mismatched Glass and ModePicker recovery record. No automatic exchange allowed.'
    }
}
if ($VerifyOnly) {
    if (-not $paired) { throw 'Both apps are required for pair verification.' }
    if ($Source) {
        [void](Get-PairStamp $Source '.exe')
        [void](Get-PairStamp $Ctx.V2Dir '.exe')
        Write-Output 'Candidate and installed x64 pairs readable'
    } else {
        Assert-Pair '.exe' $manifest
        Assert-Pair '.previous.exe' (Get-Previous $manifest)
        Write-Output 'Current and previous pairs verified'
    }
    return
}

# Publish membership last. Optional payloads left by another build must never
# enter this exchange, including on a later -Apply or a second -Rollback.
$stageList = Join-Path $Ctx.V2Dir 'payload.staged'
$rollbackList = Join-Path $Ctx.V2Dir 'payload.rollback'

# ---- 1. stage: the new build beside the old as <name>.new (V2 may keep running) ----
if (-not $Apply -and -not $Rollback) {
    if (-not $Source) {
        $Source = Invoke-Build -ModePicker:(Test-Path -LiteralPath (Join-Path $Ctx.V2Dir 'ModePickerV2.exe')) `
            -NoFriday:(-not (Test-Path -LiteralPath (Join-Path $Ctx.V2Dir 'GlassV2Friday.exe')))
    }
    if ($paired -and -not $WhatIfPreference) { $sourceStamp = Get-PairStamp $Source '.exe' }
    $staged = @()
    foreach ($name in $Payload.Keys) {
        $to = Join-Path $Ctx.V2Dir $Payload[$name]
        $from = Join-Path $Source $name
        if (-not (Test-Path -LiteralPath $to) -or -not (Test-Path -LiteralPath $from)) { continue }   # only what is installed
        if (-not $staged -and (Test-Path -LiteralPath $stageList)) {
            Invoke-Change 'Invalidate the previous stage' { Remove-Item -LiteralPath $stageList -Force }
        }
        Invoke-Change "Stage $name -> $($Payload[$name]).new" { Copy-Item -LiteralPath $from -Destination "$to.new" -Force }
        $staged += $Payload[$name]
    }
    if (-not $staged -and -not $WhatIfPreference) { throw "Nothing in $Source matches what is installed. Nothing was changed." }
    if ($paired -and -not $WhatIfPreference) {
        if ((Get-PairStamp $Ctx.V2Dir '.exe.new') -cne $sourceStamp) { throw 'Staged files do not match the source pair.' }
        [IO.File]::WriteAllText("$manifest.new", $sourceStamp)
    }
    if (-not $WhatIfPreference) {
        if ($paired) {
            # Refresh the Settings recovery entry point when updating from the checkout.
            $dest = Join-Path $Ctx.V2Dir 'install'
            if ($PSScriptRoot -ne $dest -and (Test-Path -LiteralPath $dest)) {
                # Both files together: update-v2.ps1 calls functions of the common.ps1 beside it.
                Copy-Item -LiteralPath $PSCommandPath, (Join-Path $PSScriptRoot 'common.ps1') -Destination $dest -Force
            }
        }
        [IO.File]::WriteAllLines($stageList, [string[]]$staged)
    }
    if ($StageOnly) { Write-Host 'Staged. Settings > About > Install now (or update-v2.ps1 -Apply) puts it in.'; return }
}

# ---- 2. what changes places ----
$members = $Payload.Values
if ($Rollback -and (Test-Path -LiteralPath $rollbackList)) {
    $members = [IO.File]::ReadAllLines($rollbackList)
} elseif (-not $Rollback -and -not $WhatIfPreference) {
    if (-not (Test-Path -LiteralPath $stageList)) {
        if (Test-Path -LiteralPath (Join-Path $Ctx.V2Dir 'GlassV2.exe.new')) {
            throw 'Missing stage record. Stage the complete build again before applying.'
        }
        Write-Host 'Nothing staged. Nothing was changed.'
        return
    }
    $members = [IO.File]::ReadAllLines($stageList)
}
$moves = @(foreach ($name in $Payload.Values) {
    if ($name -notin $members) { continue }
    $file = Join-Path $Ctx.V2Dir $name
    $prev = Get-Previous $file
    if (-not (Test-Path -LiteralPath $file)) { continue }
    if ($Rollback -and (Test-Path -LiteralPath $prev)) { [pscustomobject]@{ File = $file; Incoming = $prev; Old = $prev } }
    elseif (-not $Rollback -and (Test-Path -LiteralPath "$file.new")) { [pscustomobject]@{ File = $file; Incoming = "$file.new"; Old = $prev } }
})
if (-not $WhatIfPreference -and (-not $Rollback -or (Test-Path -LiteralPath $rollbackList)) -and
    ($moves.Count -ne $members.Count -or 'GlassV2.exe' -notin $members -or ($paired -and 'ModePickerV2.exe' -notin $members))) {
    throw 'Incomplete payload set. Nothing was swapped.'
}
if (-not $moves) { Write-Host $(if ($Rollback) { 'No previous build to go back to. Nothing was changed.' } else { 'Nothing staged. Nothing was changed.' }); return }
$why = Get-GameReason
if ($why -and -not $Force) { throw "Not now: $why. The new build stays staged: run update-v2.ps1 -Apply after the game. Nothing was swapped." }

if ($paired -and -not $WhatIfPreference) {
    $prevRecord = Get-Previous $manifest
    if ($Rollback) {
        Assert-Pair '.previous.exe' $prevRecord
        $incomingRecord = $prevRecord
    } else {
        Assert-Pair '.exe.new' "$manifest.new"
        $incomingRecord = "$manifest.new"
        if (-not (Test-Path -LiteralPath $manifest)) {
            # First upgrade from a pre-record build. Baseline only the currently installed pair.
            [IO.File]::WriteAllText($manifest, (Get-PairStamp $Ctx.V2Dir '.exe'))
        }
    }
    Assert-Pair '.exe' $manifest
    $moves += [pscustomobject]@{File=$manifest; Incoming=$incomingRecord; Old=$prevRecord}

}

# ---- 3. stop V2, swap every file (all or none), start V2 again ----
Write-Host 'Stopping V2'
$was = Stop-V2
$done = @()
$failed = $null
Invoke-Change "Swap $(@($moves | ForEach-Object { Split-Path $_.File -Leaf }) -join ', ')$(if ($Rollback) { ' with their previous build' } else { ' for the staged build (old kept as *.previous)' })" {
    try {
        foreach ($m in $moves) {
            $script:done += , (Invoke-Swap $m.File $m.Incoming $m.Old)
            Test-Fault 'swap-fail'
        }
        if ($paired) {
            Assert-Pair '.exe' $manifest
            Assert-Pair '.previous.exe' $prevRecord
        }
    } catch {
        $script:failed = $_
        for ($i = $script:done.Count - 1; $i -ge 0; $i--) { Undo-Swap $script:done[$i] }
        $script:done = @()
    }
}
# Before the restart, so the new processes get it. An older common.ps1 beside this file does not have the function.
if (Get-Command Set-TaskNormal -ErrorAction SilentlyContinue) { foreach ($name in $V2Glass, $V2Picker) { Set-TaskNormal $name } }
Write-Host 'Starting V2 again'
if (-not $done) {
    Start-V2 $was
    if ($failed) { throw "Update not applied, the running build is back as it was: $failed" }
} else {
    # Keep every parked file until the restarted pair is healthy.
    try {
        Start-V2 $was -Candidate
        if ($was) { Assert-Started $was }
        if (-not $Rollback) {
            Grant-GlassTaskToggle
            # Replace the rollback list only after the new apps pass startup.
            if (Test-Path -LiteralPath $rollbackList) {
                [IO.File]::Replace($stageList, $rollbackList, [System.Management.Automation.Language.NullString]::Value)
            } else {
                [IO.File]::Move($stageList, $rollbackList)
            }
        }
    } catch {
        $reason = $_
        Write-Warning 'V2 startup failed. Restoring the original files.'
        [void](Stop-V2)
        for ($i = $done.Count - 1; $i -ge 0; $i--) { Undo-Swap $done[$i] }
        if ($paired) { Assert-Pair '.exe' $manifest }
        if (-not $Rollback) {
            Remove-Item -LiteralPath $stageList -Force -ErrorAction Continue
            foreach ($s in $done) {
                Move-Item -LiteralPath $s.Incoming -Destination (Get-Previous $s.File 'failed') -Force -ErrorAction Continue
            }
        }
        Start-V2 $was
        if ($was) { Assert-Started $was }
        throw "Update failed. Original build restored: $reason"
    }
    foreach ($s in $done) { Complete-Swap $s }
}
Write-Host $(if ($Rollback) { 'Done: the previous build is back (run -Rollback again to undo).' } else { 'Done: updated. update-v2.ps1 -Rollback goes back one step.' })
