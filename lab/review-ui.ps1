# Render the demo's own GL surface at three egui pixel densities.
[CmdletBinding()]
param([switch]$Fullscreen, [ValidateSet('Auto','50%','60%','70%','80%','90%','100%')][string]$UiScale='Auto')
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path "$PSScriptRoot\..\target\release\Vesper.exe").Path
$dir = Join-Path "$PSScriptRoot\..\runs" ("M1-" + (Get-Date -Format yyyyMMdd-HHmmss-fff))
$previous = $env:VESPER_REVIEW_DIR
$scale = $env:VESPER_REVIEW_SCALE
$full = $env:VESPER_REVIEW_FULLSCREEN
$preference = $env:VESPER_REVIEW_UI_SCALE
try {
    $env:VESPER_REVIEW_UI_SCALE = $UiScale
    $factor = if ($UiScale -eq 'Auto') { 1.0 } else { [double]$UiScale.TrimEnd('%') / 100 }
    $env:VESPER_REVIEW_FULLSCREEN = if ($Fullscreen) { '1' } else { $null }
    $samples = if ($Fullscreen) { 'Fullscreen' } else { 100,125,150 }
    foreach ($density in $samples) {
        $output = New-Item -ItemType Directory -Path (Join-Path $dir "$density")
        $env:VESPER_REVIEW_DIR = $output.FullName
        $env:VESPER_REVIEW_SCALE = "$density"
        $app = Start-Process -FilePath $exe -WindowStyle Hidden -PassThru
        if (!$app.WaitForExit(30000) -or $app.ExitCode -ne 0) {
            throw "Review render failed at $density%"
        }
        $rendered = Get-Content -LiteralPath (Join-Path $output.FullName 'pixels-per-point.txt')
        if ($Fullscreen) {
            Add-Type -AssemblyName System.Drawing
            $homeImage = [System.Drawing.Image]::FromFile((Join-Path $output.FullName 'Home.png'))
            try {
                $expected = [math]::Min($homeImage.Width/1400, $homeImage.Height/860)
                if ($UiScale -eq 'Auto' -and $expected -ge 1.1) { $expected *= 0.9 } else { $expected *= $factor }
                if ($homeImage.Width -eq 1400 -and $homeImage.Height -eq 892) { throw 'Review did not enter fullscreen' }
                if ([math]::Abs([double]$rendered - $expected) -gt 0.001) { throw "Wrong fullscreen density $rendered" }
                Write-Host "$($homeImage.Width) x $($homeImage.Height) at $rendered pixels per design point"
            } finally {
                $homeImage.Dispose()
            }
        } elseif ([math]::Abs([double]$rendered - $density * $factor / 100) -gt 0.001) { throw "Unexpected pixel density $rendered" }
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
    $env:VESPER_REVIEW_FULLSCREEN = $full
    $env:VESPER_REVIEW_UI_SCALE = $preference
}
