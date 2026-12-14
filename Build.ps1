# Embed the approved instructions so an installed copy needs only the executable.
param([string]$Out = (Join-Path $PSScriptRoot 'ModePicker.exe'))
$compiler = Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
$prompts = Join-Path $PSScriptRoot 'modepicker-ai-prompt-library.md'
$sources = @('ModePicker.cs', 'Assistant.cs', 'AiWebSearch.cs') | ForEach-Object { Join-Path $PSScriptRoot $_ }
& $compiler /nologo /optimize+ /target:winexe /platform:x64 /codepage:65001 /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.Web.Extensions.dll "/resource:$prompts,ModePicker.Prompts" "/out:$Out" $sources
if ($LASTEXITCODE -ne 0) { throw "ModePicker build failed ($LASTEXITCODE)" }
"Built: $Out"
