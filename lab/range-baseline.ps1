# One timing-only off/off session, two consecutive analysis windows. No video or input.
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateRange(1,2147483647)][int]$GameId)
$ErrorActionPreference='Stop'
$game=Get-Process -Id $GameId
if($game.ProcessName -ne 'RainbowSix'){throw 'Select the running RainbowSix game process'}
if(Get-Process -Name Vesper -ErrorAction SilentlyContinue){throw 'Quit the Vesper demo before the baseline'}
$pm=(Resolve-Path "$PSScriptRoot\..\.tools\PresentMon.exe").Path
if((Get-AuthenticodeSignature -LiteralPath $pm).Status -ne 'Valid' -or
   (Get-FileHash -LiteralPath $pm).Hash -ne '809C339627136CB618B1C702A330045614D90BED42A9A4C74F0D817D8142845A'){
    throw 'Expected the verified PresentMon 2.6.1 build'
}
$stamp=Get-Date -Format yyyyMMdd-HHmmss-fff
$dir=(New-Item -ItemType Directory -Path "$PSScriptRoot\..\runs\Range-$stamp").FullName
$csv=Join-Path $dir 'timing.csv'
$options=@('--process_id',$GameId,'--no_track_input','--no_track_gpu','--no_console_stats',
    '--v1_metrics','--session_name',"VesperRange$stamp",'--delay',15,'--timed',245,
    '--terminate_after_timed','--terminate_on_proc_exit','--output_file',('"' + $csv + '"'))
function Get-RangeState {
    [ordered]@{
        at=(Get-Date -Format o)
        gpu=(nvidia-smi --query-gpu=name,driver_version,temperature.gpu,clocks.gr,utilization.gpu,utilization.encoder --format=csv,noheader)
        power=(powercfg /getactivescheme)
        demoRunning=[bool](Get-Process -Name Vesper -ErrorAction SilentlyContinue)
    }
}
$before=Get-RangeState
if($game.HasExited){throw 'Game exited'}
Write-Host $dir
# Only the pinned Intel executable receives elevation. No group or policy changes.
$process=Start-Process -FilePath $pm -Verb RunAs -WindowStyle Hidden -ArgumentList $options -PassThru
Write-Host "Started PresentMon $($process.Id) at $(Get-Date -Format o)"
if(!$process.WaitForExit(290000)){throw 'PresentMon exceeded the timing window'}
[ordered]@{
    gameId=$GameId
    processName='RainbowSix'
    presentMon='2.6.1' # Pinned by hash above. The executable's ProductVersion is empty.
    options=$options
    before=$before
    after=(Get-RangeState)
    exited=$game.HasExited
    exitCode=$process.ExitCode
} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $dir 'session.json')
if($process.ExitCode -ne 0 -or !(Test-Path $csv)){throw 'PresentMon failed to return a trace'}
Get-Content -LiteralPath $csv -TotalCount 2
