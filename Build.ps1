# Compiles ModePicker.cs into ModePicker.exe (no PowerShell needed to run it).
param([string]$Out = (Join-Path $PSScriptRoot 'ModePicker.exe'))
$src = Join-Path $PSScriptRoot 'ModePicker.cs'
Add-Type -TypeDefinition (Get-Content $src -Raw -Encoding UTF8) -ReferencedAssemblies System.Windows.Forms, System.Drawing `
  -OutputAssembly $Out -OutputType WindowsApplication
"Built: $Out"
