<# Installs Vesper for this Windows account, without administrator rights.
   -Remove takes the program away. Clips and settings always stay. #>
param([string]$Folder = "$env:LOCALAPPDATA\Programs\Vesper", [switch]$Remove, [switch]$NoShortcuts)
$ErrorActionPreference = 'Stop'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Vesper'
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Vesper'
$Folder = [IO.Path]::GetFullPath($Folder)

$running = Get-Process Vesper -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Folder\*" }
if ($running) { throw 'Vesper is open. Quit it from the tray first, then try again.' }
$ours = Test-Path "$Folder\package.json"
if ((Test-Path $Folder) -and -not $ours -and (Get-ChildItem $Folder -Force)) { throw "$Folder holds other files. Nothing was changed." }

function Remove-Program {
    # Only what the package brought and Vesper's own session logs.
    foreach ($n in 'Vesper.exe', 'lab', 'target', '.tools', 'Licences', 'runs', 'Install.cmd', 'install.ps1', 'package.json') {
        if (Test-Path "$Folder\$n") { Remove-Item "$Folder\$n" -Recurse -Force }
    }
}
if ($Remove) {
    if (-not $ours) { throw 'Vesper is not installed here.' }
    Set-Location $env:TEMP
    Remove-Program
    if (-not (Get-ChildItem $Folder -Force)) { Remove-Item $Folder }
    if (-not $NoShortcuts) {
        Remove-Item $menu -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item $entry -ErrorAction SilentlyContinue
    }
    'Vesper was removed. Your clips and settings were kept.'
    return
}

$source = $PSScriptRoot
$package = Get-Content "$source\package.json" -Raw -Encoding utf8 | ConvertFrom-Json
foreach ($file in $package.files.PSObject.Properties) {
    if ((Get-FileHash (Join-Path $source $file.Name)).Hash -ne $file.Value) { throw "$($file.Name) is damaged. Unpack the zip again." }
}
# A complete copy first, so that a failure leaves the old version in place.
$new = "$Folder.new"
if (Test-Path $new) { Remove-Item $new -Recurse -Force }
Copy-Item $source $new -Recurse
if ($ours) { Remove-Program }
$null = New-Item -ItemType Directory -Force $Folder
Get-ChildItem $new -Force | Move-Item -Destination $Folder
Remove-Item $new

if (-not $NoShortcuts) {
    $null = New-Item -ItemType Directory -Force $menu
    $shell = New-Object -ComObject WScript.Shell
    foreach ($item in @('Vesper', ''), @('Vesper (safe mode)', '--safe-mode')) {
        $link = $shell.CreateShortcut("$menu\$($item[0]).lnk")
        $link.TargetPath = "$Folder\Vesper.exe"
        $link.Arguments = $item[1]
        $link.WorkingDirectory = $Folder
        $link.Save()
    }
    $null = New-Item $entry -Force
    $remove = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$Folder\install.ps1`" -Remove"
    if ($Folder -ne [IO.Path]::GetFullPath("$env:LOCALAPPDATA\Programs\Vesper")) { $remove += " -Folder `"$Folder`"" }
    foreach ($v in @{ DisplayName = 'Vesper'; DisplayVersion = $package.version; DisplayIcon = "$Folder\Vesper.exe"
            InstallLocation = $Folder; UninstallString = $remove }.GetEnumerator()) { Set-ItemProperty $entry $v.Key $v.Value }
}
"Vesper $($package.version) is installed in $Folder"
