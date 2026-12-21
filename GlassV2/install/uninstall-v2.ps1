# Removes V2: its tasks and its install folder (to the Recycle Bin). V1 is never touched.
# Refuses while V2 is the live desktop: run rollback-to-v1.ps1 first.
#
#   .\uninstall-v2.ps1                    keeps V2's own settings, logs and cache (%LOCALAPPDATA%\GlassV2)
#   .\uninstall-v2.ps1 -RemoveData        recycles those too
#   .\uninstall-v2.ps1 -Root <dir> ...    rehearse on a fake tree (see common.ps1);  -WhatIf  show the steps only
[CmdletBinding(SupportsShouldProcess)]
param([string]$Root, [switch]$RemoveData)
. (Join-Path $PSScriptRoot 'common.ps1')
$Ctx = New-Context $Root

if (Read-State) { throw 'V2 is the live desktop (switch-state.json is there): run rollback-to-v1.ps1 first. Nothing was changed.' }

foreach ($app in $V2Apps) { [void](Stop-App $app) }
foreach ($name in $V2Tasks) { Remove-Task $name }

function Remove-ToRecycleBin([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return }
    Invoke-Change "Recycle $Path" {
        if ($Ctx.Fake) {
            $bin = Join-Path $Ctx.Root 'RecycleBin'
            New-Item -ItemType Directory -Force -Path $bin | Out-Null
            Move-Item -LiteralPath $Path -Destination (Join-Path $bin ((Split-Path $Path -Leaf) + '-' + (Get-Date).Ticks))
            return
        }
        Add-Type -AssemblyName Microsoft.VisualBasic
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($Path, 'OnlyErrorDialogs', 'SendToRecycleBin')
    }
}
Remove-ToRecycleBin $Ctx.V2Dir
if ($RemoveData) { Remove-ToRecycleBin $Ctx.V2Data }
Write-Host 'Done: V2 removed. V1 is untouched.'
