# Render the demo's own GL surface at three egui pixel densities.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path "$PSScriptRoot\..\target\release\Vesper.exe").Path
$dir = Join-Path "$PSScriptRoot\..\runs" ("M1-" + (Get-Date -Format yyyyMMdd-HHmmss-fff))
$previous = $env:VESPER_REVIEW_DIR
$scale = $env:VESPER_REVIEW_SCALE
try {
    foreach ($density in 100,125,150) {
        $output = New-Item -ItemType Directory -Path (Join-Path $dir "$density")
        $env:VESPER_REVIEW_DIR = $output.FullName
        $env:VESPER_REVIEW_SCALE = "$density"
        $app = Start-Process -FilePath $exe -WindowStyle Hidden -PassThru
        if (!$app.WaitForExit(30000) -or $app.ExitCode -ne 0) {
            throw "Review render failed at $density%"
        }
        $rendered = Get-Content -LiteralPath (Join-Path $output.FullName 'pixels-per-point.txt')
        if ([double]$rendered * 100 -ne $density) { throw "Unexpected pixel density $rendered" }
        foreach ($name in 'Home','Library','Capture','Studio','Live','Capture-draft','Live-draft','Settings') {
            if (!(Get-Item -LiteralPath (Join-Path $output.FullName "$name.png")).Length) {
                throw "Empty $name render at $density%"
            }
        }
        Write-Output $output.FullName
    }
} finally {
    $env:VESPER_REVIEW_DIR = $previous
    $env:VESPER_REVIEW_SCALE = $scale
}
