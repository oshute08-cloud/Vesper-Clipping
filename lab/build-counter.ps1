$ErrorActionPreference='Stop'
Push-Location "$PSScriptRoot\.."
try {
    $vs = & 'C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe' -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$vs) {throw 'MSVC x64 is required'}
    New-Item -ItemType Directory -Force target\release | Out-Null
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\counter.cpp /Fo:target\release\counter.obj /Fe:target\release\counter.exe user32.lib d3d11.lib dxgi.lib"
    if ($LASTEXITCODE) {throw "Counter build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\wgc.cpp /Fo:target\release\wgc.obj /Fe:target\release\wgc.exe user32.lib d3d11.lib dxgi.lib windowsapp.lib"
    if ($LASTEXITCODE) {throw "WGC probe build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\silent-clock.cpp /Fo:target\release\silent-clock.obj /Fe:target\release\silent-clock.exe ole32.lib"
    if ($LASTEXITCODE) {throw "Silent render clock build failed ($LASTEXITCODE)"}
} finally { Pop-Location }
