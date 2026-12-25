# Render the demo's own GL surface at three egui pixel densities.
[CmdletBinding()]
param([switch]$Fullscreen, [ValidateSet('Auto','50%','60%','70%','80%','90%','100%')][string]$UiScale='Auto', [string]$Clip)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path "$PSScriptRoot\..\target\release\Vesper.exe").Path
$dir = Join-Path "$PSScriptRoot\..\runs" ("M1-" + (Get-Date -Format yyyyMMdd-HHmmss-fff))
$previous = $env:VESPER_REVIEW_DIR
$scale = $env:VESPER_REVIEW_SCALE
$full = $env:VESPER_REVIEW_FULLSCREEN
$preference = $env:VESPER_REVIEW_UI_SCALE
$movie = $env:VESPER_REVIEW_CLIP
try {
    $env:VESPER_REVIEW_UI_SCALE = $UiScale
    $factor = if ($UiScale -eq 'Auto') { 1.0 } else { [double]$UiScale.TrimEnd('%') / 100 }
    $env:VESPER_REVIEW_FULLSCREEN = if ($Fullscreen) { '1' } else { $null }
    # With -Clip, render the player and widget editor instead of the tabs.
    $env:VESPER_REVIEW_CLIP = if ($Clip) { (Resolve-Path -LiteralPath $Clip).Path } else { $null }
    $samples = if ($Clip) { 100 } elseif ($Fullscreen) { 'Fullscreen' } else { 100,125,150 }
    foreach ($density in $samples) {
        $output = New-Item -ItemType Directory -Path (Join-Path $dir "$density")
        $env:VESPER_REVIEW_DIR = $output.FullName
        $env:VESPER_REVIEW_SCALE = "$density"
        $app = Start-Process -FilePath $exe -WindowStyle Hidden -PassThru
        if (!$app.WaitForExit(120000) -or $app.ExitCode -ne 0) {
            throw "Review render failed at $density%"
        }
        if ($Clip) {
            foreach ($name in 'Player','Player-full','Player-speed','Player-rate','Player-scrub','Player-clear','Customise','Capture-picker','Capture-desktop','Library','Library-games','Settings','Settings-recording','Settings-sound','Settings-shortcuts','Settings-storage','Settings-appearance','Settings-pc','Live-stream','Live-air','Live-scene','Studio','Studio-fade','Studio-trim','Studio-order','Studio-format','Studio-vertical','Studio-look','Studio-colour','Studio-layers','Studio-song','Studio-piece') {
                if (!(Get-Item -LiteralPath (Join-Path $output.FullName "$name.png")).Length) { throw "Empty $name render" }
            }
            # Playback skipped the cut, stopped on the last kept frame and exported.
            $report = ConvertFrom-StringData (Get-Content -Raw -LiteralPath (Join-Path $output.FullName 'studio.txt'))
            Write-Output "Studio: $($report.over) removed frames played, ended on $($report.end), $($report.export)"
            if ([int]$report.over -gt 12 -or $report.end -ne '759' -or $report.export -ne 'Export saved in Library') { throw 'Studio rehearsal failed' }
            Write-Output $output.FullName
            continue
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
    $env:VESPER_REVIEW_CLIP = $movie
}
