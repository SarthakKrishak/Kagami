# Builds dist\Kagami.exe, a single file that runs on any 64-bit Windows 10 or 11 PC,
# and puts the same file on the website in website\.
#   .\build.ps1              build only
#   .\build.ps1 -Shortcut    also add Kagami to the Start menu
param([switch]$Shortcut)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$runtime = Join-Path $root 'runtime'
$dist = Join-Path $root 'dist'

# adb and the phone-side server come from the official scrcpy release, pinned by checksum.
$needed = 'adb.exe', 'AdbWinApi.dll', 'AdbWinUsbApi.dll', 'scrcpy-server'
if ($needed | Where-Object { -not (Test-Path (Join-Path $runtime $_)) }) {
    $url = 'https://github.com/Genymobile/scrcpy/releases/download/v5.2/scrcpy-win64-v5.2.zip'
    $sha = 'f5f70ed1f7fa09577f1b6d79743623bfd52f325c5e4d3c37eec6771d8234e0fa'
    $temp = Join-Path ([IO.Path]::GetTempPath()) ('kagami-' + [guid]::NewGuid())
    New-Item -ItemType Directory $temp, $runtime -Force | Out-Null
    Write-Host 'Downloading adb and scrcpy-server...'
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest $url -OutFile "$temp\s.zip" -UseBasicParsing
    if ((Get-FileHash "$temp\s.zip" -Algorithm SHA256).Hash -ne $sha) { throw 'The download does not match its checksum.' }
    Expand-Archive "$temp\s.zip" "$temp\x"
    $from = (Get-ChildItem "$temp\x" -Recurse -Filter adb.exe).DirectoryName
    $needed | ForEach-Object { Copy-Item (Join-Path $from $_) $runtime }
    Copy-Item "$from\LICENSE.txt" "$runtime\scrcpy-LICENSE.txt"
    Remove-Item $temp -Recurse -Force
}

Push-Location $root
try { cargo build --release --bin Kagami } finally { Pop-Location }
if ($LASTEXITCODE) { throw 'Build failed.' }

New-Item -ItemType Directory $dist -Force | Out-Null
$exe = Join-Path $dist 'Kagami.exe'
Copy-Item "$root\target\release\Kagami.exe" $exe -Force

# The website offers this exact file, so its version, size and checksum are updated along with it.
# Installed copies read latest.txt and offer the update when its version is higher than theirs.
Copy-Item $exe "$root\website\Kagami.exe" -Force
$page = "$root\website\index.html"
$html = [IO.File]::ReadAllText($page)
$size = '{0:N0} MB' -f ((Get-Item $exe).Length / 1MB)
$hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
[IO.File]::WriteAllText("$root\website\latest.txt", "version=$version`nsha256=$hash`n")
$html = $html -replace '(<span id="version">)[^<]*', "`${1}$($version -replace '^(\d+\.\d+)\.0$', '$1')"
$html = $html -replace '(<span id="size">)[^<]*', "`${1}$size" -replace '(<code id="sha">)[^<]*', "`${1}$hash"
[IO.File]::WriteAllText($page, $html)

if ($Shortcut) {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Programs'))\Kagami.lnk")
    $link.TargetPath = $exe
    $link.WorkingDirectory = $dist
    $link.Save()
    Write-Host 'Added Kagami to the Start menu.'
}
Write-Host "Ready: $exe"
