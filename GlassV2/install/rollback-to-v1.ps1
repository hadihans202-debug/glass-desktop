# One step back to V1: V2 stops (or is already gone after a crash), Windows' taskbar and work area are put back,
# every sign-in task goes back to its state in switch-state.json, and V1 Glass + V1 ModePicker start again.
# Without a switch-state.json (deleted, or a switch that never got that far) it puts back the defaults:
# V1 tasks on, V2 tasks off. Safe to run more than once.
#
#   .\rollback-to-v1.ps1                  refuses while a game runs or a game's power mode is still owed
#   .\rollback-to-v1.ps1 -Force           rolls back anyway (emergency)
#   .\rollback-to-v1.ps1 -Root <dir> ...  rehearse on a fake tree (see common.ps1);  -WhatIf  show the steps only
[CmdletBinding(SupportsShouldProcess)]
param([string]$Root, [switch]$Force)
. (Join-Path $PSScriptRoot 'common.ps1')
$Ctx = New-Context $Root
Invoke-Rollback -Force:$Force
Write-Host 'Done: V1 is live again. V2 stays installed (its tasks are off).'
