# Registers "GHelper Mode Picker" to start at logon (as admin, like G-Helper, so its hotkeys reach G-Helper) and starts it now.
# Run from an admin PowerShell.
$user = "$env:USERDOMAIN\$env:USERNAME"
$installed = Join-Path $env:ProgramFiles 'G14 Tools\ModePicker\ModePicker.exe'
if (!(Test-Path -LiteralPath $installed -PathType Leaf)) { throw "Install ModePicker in Program Files before registering its startup task: $installed" }
$action = New-ScheduledTaskAction -Execute $installed
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
# Must start on battery and keep running when unplugged
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskName 'GHelper Mode Picker' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Description 'Asks which G-Helper mode to use when the charger is plugged in or removed.' -Force | Out-Null
Start-ScheduledTask -TaskName 'GHelper Mode Picker'
"Installed and running. Remove with Uninstall.ps1."
