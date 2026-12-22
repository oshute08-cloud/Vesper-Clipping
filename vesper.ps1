[CmdletBinding()]
param(
    [ValidateSet('setup','doctor','test','verify','bench','report')]
    [string]$Task = 'doctor',
    [string]$Downloads = 'C:\Vesper Project'
)
$ErrorActionPreference = 'Stop'
$bin = Join-Path $PSScriptRoot '.tools'
$kit = Join-Path $Downloads 'Vesper-Build-Kit'
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$wpt = "${env:ProgramFiles(x86)}\Windows Kits\10\Windows Performance Toolkit"
$oldPath = $env:Path
$env:Path = "$bin;$HOME\.cargo\bin;$env:ProgramFiles\Git\cmd;$wpt;$oldPath"
function Test-Compiler {
    if (Test-Path $vswhere) {
        return [bool](& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
    }
    return $false
}
function Invoke-Installer([string]$Name,[string]$Arguments) {
    $file = Join-Path $Downloads $Name
    if ($Name -eq 'rustup-init.exe') {
        if ((Get-FileHash $file).Hash -ne '0DC87B5146CAE6CC2F7DD73BA0C44D5937CDBB50B3937D6A5BB3B9A8F303876B') { throw 'Unexpected rustup download' }
    } elseif ((Get-AuthenticodeSignature $file).Status -ne 'Valid') { throw "Invalid signature for $Name" }
    $process = Start-Process -FilePath $file -ArgumentList $Arguments -PassThru -Wait
    if ($process.ExitCode -eq 3010) { throw 'Restart Windows and rerun setup.' }
    if ($process.ExitCode -ne 0) { throw "$Name exited with $($process.ExitCode)" }
}
function Invoke-Checked {
    param([string]$Exe,[string[]]$Options)
    & $Exe @Options
    if ($LASTEXITCODE -ne 0) { throw "$Exe exited with $LASTEXITCODE" }
}
Push-Location $PSScriptRoot
try {
    if ($Task -eq 'setup') {
        if (!(Get-Command git.exe -ErrorAction SilentlyContinue)) {
            Invoke-Installer 'Git-2.56.1.2-64-bit.exe' '/SILENT /NORESTART /SP-'
        }
        if (!(Test-Compiler)) {
            Invoke-Installer 'VisualStudioSetup.exe' '--wait --passive --norestart --add Microsoft.VisualStudio.Workload.NativeDesktop --includeRecommended'
        }
        if (!(Test-Compiler)) { throw 'Check Desktop development with C++ in Visual Studio Installer.' }
        if (!(Get-Command rustup.exe -ErrorAction SilentlyContinue)) {
            Invoke-Installer 'rustup-init.exe' '-y --profile minimal --default-toolchain stable-x86_64-pc-windows-msvc'
        }
        Invoke-Checked rustup @('toolchain','install','stable-x86_64-pc-windows-msvc','--profile','minimal','--component','rustfmt,clippy')
        if (!(Get-Command py.exe -ErrorAction SilentlyContinue)) {
            Add-AppxPackage -Path (Join-Path $Downloads 'python-manager-26.5.msix')
        }
        if (!(Get-Command pymanager.exe -ErrorAction SilentlyContinue) -and !(Get-Command py.exe -ErrorAction SilentlyContinue)) {
            throw 'Enable Python Install Manager execution aliases and rerun setup.'
        }
        if (Get-Command pymanager.exe -ErrorAction SilentlyContinue) {
            Invoke-Checked pymanager @('install','3.12')
        }
        if (!(Test-Path "$wpt\wpa.exe")) {
            Invoke-Installer 'adksetup.exe' '/features OptionId.WindowsPerformanceToolkit /passive /norestart'
        }
        New-Item -ItemType Directory -Force $bin | Out-Null
        $archive = Join-Path $Downloads 'ffmpeg-2026-12-21-git-2d91dece3c-full_build.7z'
        if ((Get-FileHash $archive).Hash -ne '76D3EF9540562D86149CCAFCA793B8F9C7E5C55D72B3F98FBB2A579CE21B8D67') { throw 'Unexpected FFmpeg archive' }
        Invoke-Checked tar.exe @('-xf',$archive,'-C',$bin,'--strip-components','2','*/bin/*.exe')
        $pm = Join-Path $Downloads 'PresentMon-2.6.1-x64.exe'
        if ((Get-AuthenticodeSignature $pm).Status -ne 'Valid') { throw 'Invalid PresentMon signature' }
        Copy-Item $pm "$bin\PresentMon.exe" -Force
    }
    $python = 'py.exe'
    $flags = @('-3.12','-B')
    $installed = "$HOME\AppData\Local\Python\pythoncore-3.12-64\python.exe"
    if (Test-Path $installed) { $python = $installed; $flags = @('-B') } elseif (!(Get-Command py.exe -ErrorAction SilentlyContinue)) {
        $python = "$HOME\.cache\codex-runtimes\codex-primary-runtime\dependencies\python\python.exe"
        $flags = @('-B')
    }
    if ($Task -in 'doctor','setup','report') {
        $info = [ordered]@{ MSVC = Test-Compiler; Python = [bool](Get-Command $python -ErrorAction SilentlyContinue) }
        foreach ($tool in 'git','gh','rustup','cargo','rustc','ffmpeg','ffprobe','PresentMon','wpa','xperf','nvidia-smi') {
            $info[$tool] = (Get-Command "$tool.exe" -ErrorAction SilentlyContinue).Source
        }
        if ($Task -eq 'report') { $info | ConvertTo-Json } else { [pscustomobject]$info | Format-List }
    }
    if ($Task -in 'setup','test','verify') {
        $tc = '+stable-x86_64-pc-windows-msvc'
        Invoke-Checked cargo @($tc,'test','--workspace','--all-targets')
        Invoke-Checked cargo @($tc,'clippy','--workspace','--all-targets','--','-D','warnings')
        Invoke-Checked cargo @($tc,'build','--release','--workspace')
    }
    if ($Task -in 'setup','verify','bench') {
        Invoke-Checked $python ($flags + @('-m','unittest','discover','-s','lab','-p','test_measure.py'))
        Invoke-Checked $python ($flags + @("$kit\Performance\test_tools.py"))
        Invoke-Checked $python ($flags + @("$kit\Performance\check_clip.py",'--frames','720',"$kit\Vesper-Audio-120.mp4"))
    }
    if ($Task -eq 'bench') {
        foreach ($preset in 'p3','p1','p5') {
            Write-Host "Synthetic NVENC $preset"
            Invoke-Checked ffmpeg @('-nostdin','-hide_banner','-benchmark','-i',"$kit\Vesper-Audio-120.mp4",'-map','0:v','-c:v','h264_nvenc','-preset',$preset,'-g','120','-bf','0','-rc-lookahead','0','-rc','cbr','-b:v','40M','-f','null','-')
        }
    }
} finally {
    Pop-Location
    $env:Path = $oldPath
}
