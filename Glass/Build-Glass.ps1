# Compiles Glass from src\*.cs with the .NET Framework compiler that ships with Windows (no SDK needed).
param([string]$Out = (Join-Path $PSScriptRoot 'Glass.exe'))
$fw  = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319"
$wpf = "$fw\WPF"
$md  = "$env:WINDIR\System32\WinMetadata"
$refs = @(
  "$wpf\PresentationFramework.dll", "$wpf\PresentationCore.dll", "$wpf\WindowsBase.dll", "$fw\System.Xaml.dll", "$wpf\UIAutomationClient.dll", "$wpf\UIAutomationTypes.dll",
  'System.dll', 'Microsoft.VisualBasic.dll', 'System.Core.dll', 'System.Data.dll', 'System.Drawing.dll', 'System.Windows.Forms.dll', 'Microsoft.CSharp.dll', 'System.Management.dll',
  "$fw\System.Web.Extensions.dll",
  "$fw\System.Runtime.dll", "$fw\System.Threading.Tasks.dll", "$fw\System.Runtime.WindowsRuntime.dll", "$fw\System.Runtime.InteropServices.WindowsRuntime.dll",
  "$md\Windows.Foundation.winmd", "$md\Windows.Media.winmd", "$md\Windows.Storage.winmd", "$md\Windows.Devices.winmd", "$md\Windows.Networking.winmd", "$md\Windows.Security.winmd", "$md\Windows.UI.winmd", "$md\Windows.ApplicationModel.winmd", "$md\Windows.Graphics.winmd"
) | ForEach-Object { "/r:$_" }
$src = Get-ChildItem (Join-Path $PSScriptRoot 'src') -Filter *.cs | ForEach-Object { $_.FullName }
Remove-Item -LiteralPath $Out -ErrorAction SilentlyContinue # (csc leaves an older exe in place on errors: never deploy that by mistake)
& "$fw\csc.exe" /nologo /optimize+ /target:winexe /platform:x64 "/out:$Out" $refs $src
if ($LASTEXITCODE -eq 0) { "Built: $Out" } else { "Build failed ($LASTEXITCODE)" }
exit $LASTEXITCODE
