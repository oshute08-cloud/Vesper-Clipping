$ErrorActionPreference='Stop'
Push-Location "$PSScriptRoot\.."
try {
    $vs = & 'C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe' -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$vs) {throw 'MSVC x64 is required'}
    New-Item -ItemType Directory -Force target\release | Out-Null
    $header='.tools\nvEncodeAPI.h'
    if (!(Test-Path $header)) {
        New-Item -ItemType Directory -Force .tools | Out-Null
        Invoke-WebRequest -Uri 'https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/e844e5b26f46bb77479f063029595293aa8f812d/include/ffnvcodec/nvEncodeAPI.h' -OutFile $header -TimeoutSec 30
    }
    if ((Get-FileHash $header).Hash -ne '4FE4094541EF0F8A13249D97A8692DC5F835A6E9DD42EEADB3E2F7321D54DC7E') {
        throw 'Unexpected NVENC API header'
    }
    # AMD's encoder library is part of its driver. These only describe it (MIT).
    if (!(Test-Path '.tools\amf\core\Factory.h')) {
        $from='https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/AMF/v1.5.3'
        New-Item -ItemType Directory -Force .tools\amf\core,.tools\amf\components | Out-Null
        $core='AudioBuffer','Buffer','Compute','ComputeFactory','Context','CurrentTime','D3D12AMF','Data','Debug','Dump','Factory','Interface',
              'Plane','Platform','PropertyStorage','PropertyStorageEx','Result','Surface','Trace','Variant','Version','VulkanAMF'
        $parts='ColorSpace','Component','ComponentCaps','PreAnalysis','VideoEncoderVCE'
        foreach ($name in @($core | ForEach-Object {"core/$_.h"}) + @($parts | ForEach-Object {"components/$_.h"})) {
            Invoke-WebRequest -Uri "$from/amf/public/include/$name" -OutFile ".tools\amf\$name" -TimeoutSec 30
        }
        Invoke-WebRequest -Uri "$from/LICENSE.txt" -OutFile .tools\amf\LICENSE.txt -TimeoutSec 30
    }
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\counter.cpp /Fo:target\release\counter.obj /Fe:target\release\counter.exe user32.lib d3d11.lib dxgi.lib"
    if ($LASTEXITCODE) {throw "Counter build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc /I.tools lab\wgc.cpp /Fo:target\release\wgc.obj /Fe:target\release\wgc.exe user32.lib d3d11.lib dxgi.lib windowsapp.lib d3dcompiler.lib"
    if ($LASTEXITCODE) {throw "WGC probe build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\silent-clock.cpp /Fo:target\release\silent-clock.obj /Fe:target\release\silent-clock.exe ole32.lib"
    if ($LASTEXITCODE) {throw "Silent render clock build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\audio.cpp /Fo:target\release\audio.obj /Fe:target\release\audio.exe ole32.lib mmdevapi.lib"
    if ($LASTEXITCODE) {throw "Audio capture build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\read_text.cpp /Fo:target\release\read_text.obj /Fe:target\release\read_text.exe windowsapp.lib"
    if ($LASTEXITCODE) {throw "Text reader build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\stream.cpp /Fo:target\release\stream.obj /Fe:target\release\stream.exe d3d11.lib dxgi.lib d2d1.lib dwrite.lib windowscodecs.lib ole32.lib mf.lib mfplat.lib mfreadwrite.lib mfuuid.lib user32.lib"
    if ($LASTEXITCODE) {throw "Live program build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\light.cpp /Fo:target\release\light.obj /Fe:target\release\light.exe d3d11.lib dxgi.lib user32.lib windowsapp.lib d3dcompiler.lib"
    if ($LASTEXITCODE) {throw "Light recorder build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\enhance.cpp /Fo:target\release\enhance.obj /Fe:target\release\enhance.exe d3d11.lib dxgi.lib windowsapp.lib d3dcompiler.lib"
    if ($LASTEXITCODE) {throw "Picture tool build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\chart.cpp /Fo:target\release\chart.obj /Fe:target\release\chart.exe d3d11.lib windowsapp.lib d3dcompiler.lib"
    if ($LASTEXITCODE) {throw "Chart build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\tone_test.cpp /Fo:target\release\tone_test.obj /Fe:target\release\tone_test.exe d3d11.lib dxgi.lib user32.lib windowsapp.lib d3dcompiler.lib"
    if ($LASTEXITCODE) {throw "HDR test build failed ($LASTEXITCODE)"}
    & .\target\release\tone_test.exe
    if ($LASTEXITCODE) {throw "HDR test failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\hdr_strip.cpp /Fo:target\release\hdr_strip.obj /Fe:target\release\hdr_strip.exe d3d11.lib dxgi.lib user32.lib windowsapp.lib d3dcompiler.lib"
    if ($LASTEXITCODE) {throw "HDR strip build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\replay_test.cpp /Fo:target\release\replay_test.obj /Fe:target\release\replay_test.exe"
    if ($LASTEXITCODE) {throw "Replay test build failed ($LASTEXITCODE)"}
    & .\target\release\replay_test.exe
    if ($LASTEXITCODE) {throw "Replay history test failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\arena_bench.cpp /Fo:target\release\arena_bench.obj /Fe:target\release\arena_bench.exe"
    if ($LASTEXITCODE) {throw "Arena benchmark build failed ($LASTEXITCODE)"}
    & cmd.exe /d /c "call ""$vs\Common7\Tools\VsDevCmd.bat"" -no_logo -arch=x64 -host_arch=x64 && cl /nologo /std:c++20 /O2 /W4 /EHsc lab\pipe_stress.cpp /Fo:target\release\pipe_stress.obj /Fe:target\release\pipe_stress.exe"
    if ($LASTEXITCODE) {throw "Pipe stress build failed ($LASTEXITCODE)"}
} finally { Pop-Location }
