# Stops the mode picker and removes its logon task. Run from an admin PowerShell.
Stop-Process -Name ModePicker -Force -ErrorAction SilentlyContinue
Unregister-ScheduledTask -TaskName 'GHelper Mode Picker' -Confirm:$false -ErrorAction SilentlyContinue
"Removed. You can delete this folder now."
