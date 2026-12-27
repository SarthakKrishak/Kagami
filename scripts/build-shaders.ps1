# Compiles src\shaders\video.hlsl into the .cso files embedded in the app.
$ErrorActionPreference = 'Stop'
$dir = Join-Path $PSScriptRoot '..\src\shaders'
$fxc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\fxc.exe" | Sort-Object FullName | Select-Object -Last 1
if (-not $fxc) { throw 'fxc.exe not found: install the Windows 10/11 SDK.' }
foreach ($stage in 'vs', 'ps') {
    & $fxc.FullName /nologo /O3 /Qstrip_reflect /Qstrip_debug /T "${stage}_4_0" /E "${stage}_main" /Fo "$dir\video_$stage.cso" "$dir\video.hlsl"
    if ($LASTEXITCODE) { throw "shader $stage failed" }
}
