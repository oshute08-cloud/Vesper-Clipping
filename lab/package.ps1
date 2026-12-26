<# Builds dist\Vesper, a folder that runs on a PC without Rust or a
   compiler, a zip of it and VesperSetup.exe. Nothing is downloaded, signed or installed. #>
param([switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'dist\Vesper'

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
$null = New-Item -ItemType Directory -Force "$out\target\release", "$out\.tools", "$out\Licences"
Copy-Item "$root\target\package\release\Vesper.exe" $out
foreach ($n in 'wgc', 'audio', 'enhance', 'stream', 'light', 'read_text') { Copy-Item "$root\target\release\$n.exe" "$out\target\release" }
Copy-Item "$root\.tools\ffmpeg.exe" "$out\.tools"

& "$out\.tools\ffmpeg.exe" -hide_banner -L | Set-Content "$out\Licences\FFmpeg.txt" -Encoding utf8
& "$out\.tools\ffmpeg.exe" -version | Add-Content "$out\Licences\FFmpeg.txt" -Encoding utf8
Copy-Item .tools\amf\LICENSE.txt "$out\Licences\AMD AMF headers.txt"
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
Get-ChildItem $out -Recurse -File | Sort-Object FullName |
    ForEach-Object { $hashes[$_.FullName.Substring($out.Length + 1)] = (Get-FileHash $_.FullName).Hash }
[ordered]@{ version = $version; files = $hashes } | ConvertTo-Json | Set-Content "$out\package.json" -Encoding utf8

$zip = Join-Path $root "dist\Vesper-$version.zip"
if (Test-Path $zip) { Remove-Item $zip }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($out, $zip, 'Optimal', $true)
# One file with all of it, which installs itself. See ui/src/setup.
$setup = Join-Path $root 'dist\VesperSetup.exe'
$done = Start-Process "$out\Vesper.exe" '--pack', "`"$out`"", "`"$setup`"" -Wait -PassThru -WindowStyle Hidden
if ($done.ExitCode) { throw 'The setup program could not be made' }
$size = (Get-ChildItem $out -Recurse -File | Measure-Object Length -Sum).Sum / 1MB
'{0}: {1:N0} MB, zip {2:N0} MB, setup {3:N0} MB' -f $version, $size, ((Get-Item $zip).Length / 1MB), ((Get-Item $setup).Length / 1MB)
