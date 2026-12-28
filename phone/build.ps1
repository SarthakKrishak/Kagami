# Builds phone\helper.jar, the small program Kagami runs on the phone, from phone\src.
# The finished file is part of the repository, so this is only needed after changing it.
#   .\phone\build.ps1 -D8 <r8.jar>
# Needs a JDK (11 or later) and Google's R8, which contains the D8 compiler:
#   https://dl.google.com/dl/android/maven2/com/android/tools/r8/8.13.19/r8-8.13.19.jar
# phone\stubs only holds the names of the Android functions used, so no Android SDK is needed.
param([Parameter(Mandatory)][string]$D8)
$ErrorActionPreference = 'Stop'
$sha = '7712edba'
if (-not (Get-FileHash $D8 -Algorithm SHA256).Hash.ToLower().StartsWith($sha)) { Write-Warning 'Not the R8 version this was made with.' }
$temp = Join-Path ([IO.Path]::GetTempPath()) ('kagami-helper-' + [guid]::NewGuid())
New-Item -ItemType Directory "$temp\classes", "$temp\stubs" | Out-Null
try {
    $stubs = (Get-ChildItem "$PSScriptRoot\stubs" -Recurse -Filter *.java).FullName
    $source = (Get-ChildItem "$PSScriptRoot\src" -Recurse -Filter *.java).FullName
    javac -nowarn --release 8 -Xlint:-options -d "$temp\stubs" $stubs
    if ($LASTEXITCODE) { throw 'The stubs do not compile.' }
    javac -nowarn --release 8 '-Xlint:-options' -cp "$temp\stubs" -d "$temp\classes" $source
    if ($LASTEXITCODE) { throw 'The helper does not compile.' }
    java -Xmx400m -cp $D8 com.android.tools.r8.D8 --release --min-api 21 --classpath "$temp\stubs" --output "$PSScriptRoot\helper.jar" `
        (Get-ChildItem "$temp\classes" -Recurse -Filter *.class).FullName
    if ($LASTEXITCODE) { throw 'D8 failed.' }
} finally { Remove-Item $temp -Recurse -Force }
Write-Host "Ready: $PSScriptRoot\helper.jar ($((Get-Item "$PSScriptRoot\helper.jar").Length) bytes)"
