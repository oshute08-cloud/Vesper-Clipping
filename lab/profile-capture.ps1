# Standard-user synthetic desktop trial. Change the Capture controls manually.
[CmdletBinding()]
param([ValidateRange(40,240)][int]$Seconds=120)
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot\..").Path
$bin=Join-Path $root 'target\release'
$dir=(New-Item -ItemType Directory -Path "$root\runs\capture-$(Get-Date -Format yyyyMMdd-HHmmss-fff)").FullName
Write-Host $dir
if (Get-Process -Name wgc,counter -ErrorAction SilentlyContinue) {throw 'Another capture or counter is active'}
$source=Start-Process -FilePath "$bin\counter.exe" -WorkingDirectory $dir -ArgumentList "240 $Seconds trace.csv --levels" -WindowStyle Hidden -RedirectStandardOutput "$dir\source.txt" -PassThru
$clock=[Diagnostics.Stopwatch]::StartNew()
$profile=Join-Path $env:LOCALAPPDATA 'Vesper\recording.json'
while (!$source.HasExited -and $clock.Elapsed.TotalSeconds -lt $Seconds+8) {
    $qpc=[Diagnostics.Stopwatch]::GetTimestamp()
    $workers=@(Get-Process -Name Vesper,wgc,audio -ErrorAction SilentlyContinue | Where-Object { $_.Path -and (Split-Path $_.Path) -eq $bin })
    $capture=@($workers | Where-Object ProcessName -eq 'wgc')
    $preview=if (Test-Path -LiteralPath $profile) {(Get-Content -Raw -LiteralPath $profile | ConvertFrom-Json).preview} else {$true}
    $gpu=nvidia-smi --query-gpu=utilization.gpu,utilization.encoder --format=csv,noheader,nounits | Select-Object -First 1
    $usage=$gpu -split ',\s*'
    [pscustomobject]@{
        qpc=$qpc
        worker=if ($capture.Count) {$capture[0].Id} else {0}
        preview=$preview
        gpu=$usage[0]
        encoder=$usage[1]
        working_mb=[math]::Round(($workers | Measure-Object WorkingSet64 -Sum).Sum/1MB,1)
        cpu_seconds=($workers | Measure-Object CPU -Sum).Sum
    } | Export-Csv -LiteralPath "$dir\samples.csv" -Append
    Start-Sleep -Milliseconds 900
}
if (!$source.HasExited -or $source.ExitCode -ne 0) {throw 'Counter incomplete'}
Write-Host "Complete: $dir"
