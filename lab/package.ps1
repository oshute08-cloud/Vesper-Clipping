<# Builds dist\Vesper, a folder that runs on a PC without Rust, Python or a
   compiler, and a zip of it. Nothing is downloaded, signed or installed. #>
param([switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'dist\Vesper'
$python = if (Test-Path "$root\.tools\python") { "$root\.tools\python" } else { "$env:LOCALAPPDATA\Python\pythoncore-3.12-64" }

if (-not $NoBuild) {
    & "$PSScriptRoot\build-counter.ps1" | Select-String 'error|failed'
    Push-Location $root
    $flags = $env:RUSTFLAGS
    try {
        # The account name of whoever builds this stays out of the program.
        $env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$env:USERPROFILE=~"
        cargo build --release --locked -p vesper-ui --target-dir target/package
        if ($LASTEXITCODE) { throw 'Build failed' }
    } finally { $env:RUSTFLAGS = $flags; Pop-Location }
}
if (Test-Path $out) {
    # Only a folder this script made is replaced.
    if (-not (Test-Path "$out\package.json")) { throw "$out was not made by this script" }
    Remove-Item $out -Recurse -Force
}
$null = New-Item -ItemType Directory -Force "$out\lab", "$out\target\release", "$out\.tools\python", "$out\Licences"
Copy-Item "$root\target\package\release\Vesper.exe" $out
foreach ($n in 'wgc', 'audio', 'enhance', 'stream', 'read_text') { Copy-Item "$root\target\release\$n.exe" "$out\target\release" }
foreach ($n in 'ffmpeg', 'ffprobe') { Copy-Item "$root\.tools\$n.exe" "$out\.tools" }
$scripts = 'care', 'export_edit', 'extras', 'join_parts', 'live_stream', 'looks', 'measure', 'recover', 'reel', 'replay', 'rtmp',
    'selected', 'smart_cut', 'sound', 'titles'
foreach ($n in $scripts) { Copy-Item "$root\lab\$n.py" "$out\lab" }

# The parts of Python that the scripts use.
foreach ($n in 'python.exe', 'python3.dll', 'python312.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') { Copy-Item "$python\$n" "$out\.tools\python" }
$skip = 'site-packages', 'test', 'idlelib', 'tkinter', 'turtledemo', 'ensurepip', 'lib2to3', 'pydoc_data', '__pycache__', 'venv'
robocopy "$python\Lib" "$out\.tools\python\Lib" /E /XD $skip /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw 'Could not copy Python' }
robocopy "$python\DLLs" "$out\.tools\python\DLLs" /E /XF '_test*' '_tk*' 'tcl*' 'tk*' '*.ico' '*.cat' /NFL /NDL /NJH /NJS /NP | Out-Null
if ($LASTEXITCODE -ge 8) { throw 'Could not copy Python' }
$global:LASTEXITCODE = 0
# Compiled once here, so that the first start is quick and nothing is written later.
& "$out\.tools\python\python.exe" -m compileall -q --invalidation-mode unchecked-hash "$out\.tools\python\Lib" "$out\lab"

Copy-Item "$python\LICENSE.txt" "$out\Licences\Python.txt"
& "$out\.tools\ffmpeg.exe" -hide_banner -L | Set-Content "$out\Licences\FFmpeg.txt" -Encoding utf8
& "$out\.tools\ffmpeg.exe" -version | Add-Content "$out\Licences\FFmpeg.txt" -Encoding utf8
Push-Location $root
try {
    $meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
} finally { Pop-Location }
$meta.packages | Where-Object source | Sort-Object name | ForEach-Object { "$($_.name) $($_.version)  $($_.license)  $($_.repository)" } |
    Set-Content "$out\Licences\Rust libraries.txt" -Encoding utf8
$texts = "$out\Licences\Rust"
$null = New-Item -ItemType Directory $texts
foreach ($p in $meta.packages | Where-Object source) {
    Get-ChildItem (Split-Path $p.manifest_path) -File | Where-Object Name -Match '^(LICEN[CS]E|COPYING|NOTICE)' |
        ForEach-Object { Copy-Item $_.FullName "$texts\$($p.name)-$($_.Name).txt" -Force }
}
Copy-Item "$PSScriptRoot\install.ps1" $out
Copy-Item "$PSScriptRoot\Install.cmd" $out

$version = (Get-Item "$out\Vesper.exe").VersionInfo.ProductVersion
$hashes = [ordered]@{}
Get-ChildItem $out -Recurse -File | Where-Object { $_.FullName -notlike "*\python\Lib\*" } | Sort-Object FullName |
    ForEach-Object { $hashes[$_.FullName.Substring($out.Length + 1)] = (Get-FileHash $_.FullName).Hash }
[ordered]@{ version = $version; files = $hashes } | ConvertTo-Json | Set-Content "$out\package.json" -Encoding utf8

$zip = Join-Path $root "dist\Vesper-$version.zip"
if (Test-Path $zip) { Remove-Item $zip }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($out, $zip, 'Optimal', $true)
$size = (Get-ChildItem $out -Recurse -File | Measure-Object Length -Sum).Sum / 1MB
'{0}: {1:N0} MB, zip {2:N0} MB' -f $version, $size, ((Get-Item $zip).Length / 1MB)
