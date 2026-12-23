# P23 smoke test. Only operates on the fresh Vesper process tree launched here.
[CmdletBinding()]
param([ValidateRange(1,30)][int]$Seconds=3, [ValidateRange(1,100)][int]$Cycles=3,
      [switch]$Displays, [switch]$Menu)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class VesperWindowCheck {
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h,uint attribute,out int value,uint size);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int width,int height,uint flags);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int cmd);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h,uint m,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)] public static extern IntPtr GetPropW(IntPtr h,string name);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent,IntPtr after,string cls,string name);
    public static IntPtr FindTray(uint pid) {
        IntPtr h=IntPtr.Zero;
        while ((h=FindWindowExW(IntPtr.Zero,h,"VesperDemoTray","Vesper demo tray"))!=IntPtr.Zero) {
            uint owner;
            if (GetWindowThreadProcessId(h,out owner)!=0 && owner==pid) return h;
        }
        return IntPtr.Zero;
    }
    public static IntPtr NextPopup(IntPtr after) { return FindWindowExW(IntPtr.Zero,after,"#32768",null); }
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeoutW(IntPtr h,uint msg,IntPtr w,IntPtr l,uint flags,uint timeout,out IntPtr result);
    [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetMenuStringW(IntPtr menu,uint id,System.Text.StringBuilder text,int length,uint flags);
    public static string[] PopupLabels(IntPtr popup) {
        IntPtr menu;
        if (SendMessageTimeoutW(popup,0x1e1,IntPtr.Zero,IntPtr.Zero,2,500,out menu)==IntPtr.Zero) return new string[0];
        var result=new string[Math.Max(0,GetMenuItemCount(menu))];
        for (uint i=0;i<result.Length;i++) {
            var label=new System.Text.StringBuilder(120);
            GetMenuStringW(menu,i,label,120,0x400);
            result[i]=label.ToString();
        }
        return result;
    }
}
'@
$exe=(Resolve-Path "$PSScriptRoot\..\target\release\Vesper.exe").Path
if($env:VESPER_REVIEW_DIR){throw 'Clear VESPER_REVIEW_DIR before running this test'}
New-Item -ItemType Directory -Force "$PSScriptRoot\..\runs" | Out-Null
$root=Start-Process -FilePath $exe -ArgumentList '--measure-draws' -PassThru -WindowStyle Hidden
function Get-VesperCheckWindow {
    for($j=0;$j -lt 50;$j++){
        $root.Refresh()
        if($root.HasExited){throw 'Test launcher exited early'}
        $kid=Get-CimInstance Win32_Process -Filter "ParentProcessId=$($root.Id) AND Name='Vesper.exe'" | Select-Object -First 1
        if($kid){
            $child=Get-Process -Id $kid.ProcessId
            # Window creation can expose a temporary OpenGL bootstrap HWND.
            if($child.Path -eq $exe -and $child.MainWindowHandle -and
               [VesperWindowCheck]::GetPropW($child.MainWindowHandle,'VesperDemoDraws').ToInt64() -gt 0){return $child}
        }
        Start-Sleep -Milliseconds 200
    }
    throw 'No Vesper window'
}
function Measure-VesperPhase([string]$Name){
    Start-Sleep -Milliseconds 800
    $ids=@($root.Id)
    if(!$view.HasExited){
        $ids+=$view.Id
        $draws=[VesperWindowCheck]::GetPropW($handle,'VesperDemoDraws').ToInt64()
        if(!$draws){throw "Missing draw counter during $Name on window $handle of process $($view.Id)"}
    }
    $before=(Get-Process -Id $ids | Measure-Object CPU -Sum).Sum
    Start-Sleep -Seconds $Seconds
    $after=Get-Process -Id $ids
    $delta=if($ids.Count -gt 1){[VesperWindowCheck]::GetPropW($handle,'VesperDemoDraws').ToInt64()-$draws}else{0}
    $ws=Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "Name LIKE 'Vesper%'" | Where-Object {$_.IDProcess -in $ids}
    [pscustomobject]@{
        Phase=$Name
        Processes=$ids.Count
        Draws=$delta
        PrivateWorkingMiB=if($ws){[math]::Round(($ws|Measure-Object WorkingSetPrivate -Sum).Sum/1MB,2)}
        CommitMiB=[math]::Round(($after|Measure-Object PrivateMemorySize64 -Sum).Sum/1MB,2)
        CpuMs=[math]::Round((($after|Measure-Object CPU -Sum).Sum-$before)*1000,1)
        SampleSeconds=$Seconds
    }
}
function Invoke-VesperReviewButton([string]$Name,[switch]$CheckOnly){
    for($i=0;$i -lt 20;$i++){
        $view.Refresh()
        $window=[System.Windows.Automation.AutomationElement]::FromHandle($view.MainWindowHandle)
        $button=$window.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition) |
            Where-Object {$_.Current.Name -eq $Name} | Select-Object -First 1
        if($button){break}
        Start-Sleep -Milliseconds 250
    }
    if(!$button){
        $names=$window.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object {$_.Current.Name}
        throw "Missing $Name on $($view.Id). Found $($names -join ', ')"
    }
    if($CheckOnly){return}
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 650
}
function Invoke-VesperMenuItem([string]$Name) {
    [uint32]$owner=0
    [void][VesperWindowCheck]::GetWindowThreadProcessId($tray,[ref]$owner)
    if($owner -ne $root.Id -or $root.HasExited){throw 'Tray test process changed'}
    if(![VesperWindowCheck]::PostMessageW($tray,0x8029,1,0x205)){throw 'Tray right-click failed'}
    for($i=0;$i -lt 30;$i++){
        Start-Sleep -Milliseconds 100
        $popup=[IntPtr]::Zero
        do {
            $popup=[VesperWindowCheck]::NextPopup($popup)
            if($popup -eq [IntPtr]::Zero){break}
            [void][VesperWindowCheck]::GetWindowThreadProcessId($popup,[ref]$owner)
            if($owner -ne $root.Id){continue}
            $names=[VesperWindowCheck]::PopupLabels($popup)
            $item=$names | Where-Object {$_.Replace('&','') -eq $Name} | Select-Object -First 1
            if($item){
                Write-Host "Vesper menu ($Name) $($names -join ', ')"
                if($item -notmatch '&([a-z])'){throw 'No keyboard accelerator'}
                $key=[int][char]$Matches[1].ToUpperInvariant()
                if(![VesperWindowCheck]::PostMessageW($tray,0x100,$key,1)){throw 'Menu shortcut failed'}
                Start-Sleep -Milliseconds 450
                return
            }
        } while($popup -ne [IntPtr]::Zero)
    }
    throw "Missing tray option $Name. Found $($names -join ', ')"
}
$view=Get-VesperCheckWindow
$handle=$view.MainWindowHandle
Start-Sleep -Seconds 1
function Assert-VesperCorners([int]$Expected) {
    [int]$actual=0
    $hr=[VesperWindowCheck]::DwmGetWindowAttribute($handle,33,[ref]$actual,4)
    if($hr -ne 0 -or $actual -ne $Expected){throw "Corner preference $actual, expected $Expected, HRESULT $hr"}
    Write-Host "DWM corner preference $actual"
}
Assert-VesperCorners 2
Invoke-VesperReviewButton 'Capture'
Invoke-VesperReviewButton ('120 fps     '+[char]0x203A)
Invoke-VesperReviewButton 'Maximise'
Assert-VesperCorners 1
Invoke-VesperReviewButton 'Restore'
Assert-VesperCorners 2
Invoke-VesperReviewButton 'Maximise' -CheckOnly
$results=@()
$results+=Measure-VesperPhase 'Open'
Invoke-VesperReviewButton 'Minimise'
$results+=Measure-VesperPhase 'Minimised'
if(![VesperWindowCheck]::IsIconic($handle)){throw 'Minimise failed'}
[void][VesperWindowCheck]::ShowWindow($handle,9)
Start-Sleep -Milliseconds 500
for($cycle=1;$cycle -le $Cycles;$cycle++){
    if($cycle -eq 1){Invoke-VesperReviewButton 'Close to tray'}
    elseif(![VesperWindowCheck]::PostMessageW($handle,16,0,0)){throw 'Close failed'}
    if(!$view.WaitForExit(8000)){throw 'UI did not exit'}
    if($root.HasExited){throw 'Tray owner exited with the view'}
    $results+=Measure-VesperPhase 'Tray'
    $tray=[VesperWindowCheck]::FindTray($root.Id)
    if($tray -eq [IntPtr]::Zero){
        $children=Get-CimInstance Win32_Process -Filter "ParentProcessId=$($root.Id) AND Name='Vesper.exe'"
        throw "Missing tray for test process $($root.Id). Exited=$($root.HasExited), child=$($children.ProcessId)"
    }
    [uint32]$owner=0
    [void][VesperWindowCheck]::GetWindowThreadProcessId($tray,[ref]$owner)
    if($owner -ne $root.Id){throw 'Unexpected tray owner'}
    if($Menu -and $cycle -eq 1){
        try {
            Invoke-VesperMenuItem 'Turn off demo replay'
            Invoke-VesperMenuItem 'Turn on demo replay'
            Invoke-VesperMenuItem 'Save demo clip and open Library'
        } catch {
            [void][VesperWindowCheck]::PostMessageW($tray,0x001F,0,0)
            [void][VesperWindowCheck]::PostMessageW($tray,0x8029,1,0x202)
            $view=Get-VesperCheckWindow
            Invoke-VesperReviewButton 'Settings'
            Invoke-VesperReviewButton 'Quit demo'
            throw
        }
    } elseif(![VesperWindowCheck]::PostMessageW($tray,0x8029,1,0x202)){throw 'Tray restore failed'}
    $view=Get-VesperCheckWindow
    $handle=$view.MainWindowHandle
    Assert-VesperCorners 2
    if($Menu -and $cycle -eq 1){
        Invoke-VesperReviewButton 'Siege replay #01' -CheckOnly
        Invoke-VesperReviewButton 'Capture'
    }
    Invoke-VesperReviewButton ('144 fps     '+[char]0x203A) -CheckOnly
    $results+=Measure-VesperPhase 'Restored'
}
Invoke-VesperReviewButton 'Settings'
foreach($choice in '50%', '60%', '70%', '80%', '90%', '100%', 'Auto'){
    Invoke-VesperReviewButton $choice
}
Invoke-VesperReviewButton 'On'
Invoke-VesperReviewButton 'Off' -CheckOnly
Invoke-VesperReviewButton 'Return'
foreach($tab in 'Home','Library','Studio','Live','Capture'){
    $initial=[VesperWindowCheck]::GetPropW($handle,'VesperDemoDraws').ToInt64()
    Invoke-VesperReviewButton $tab
    $draws=[VesperWindowCheck]::GetPropW($handle,'VesperDemoDraws').ToInt64()-$initial
    Write-Host "$tab transition drew $draws app frames"
}
Invoke-VesperReviewButton ('144 fps     '+[char]0x203A) -CheckOnly
$results+=Measure-VesperPhase 'Static'
if($Displays){
    Add-Type -AssemblyName System.Windows.Forms
    $screens=[System.Windows.Forms.Screen]::AllScreens | Sort-Object Primary
    $checks=foreach($screen in $screens){
        $area=$screen.WorkingArea
        $width=[math]::Min(1420,$area.Width-24)
        $height=[math]::Min(910,$area.Height-24)
        $x=$area.Left+[int](($area.Width-$width)/2)
        $y=$area.Top+[int](($area.Height-$height)/2)
        # SWP_NOACTIVATE and SWP_NOZORDER. Only move the child launched here.
        [uint32]$owner=0
        [void][VesperWindowCheck]::GetWindowThreadProcessId($handle,[ref]$owner)
        if($owner -ne $view.Id -or $view.HasExited){throw 'Unexpected test window owner'}
        if(![VesperWindowCheck]::SetWindowPos($handle,0,$x,$y,$width,$height,0x14)){throw 'Move failed'}
        Start-Sleep -Milliseconds 500
        if([System.Windows.Forms.Screen]::FromHandle($handle).DeviceName -ne $screen.DeviceName){
            throw 'Window did not reach the requested monitor'
        }
        Invoke-VesperReviewButton 'Live'
        Invoke-VesperReviewButton 'Test scene locally' -CheckOnly
        Invoke-VesperReviewButton 'Capture'
        Invoke-VesperReviewButton ('144 fps     '+[char]0x203A) -CheckOnly
        $window=[System.Windows.Automation.AutomationElement]::FromHandle($handle)
        $all=$window.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition)
        $bounds=$window.Current.BoundingRectangle
        $controls=@($all | Where-Object {$_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button})
        if($controls.Count -lt 21){throw 'Incomplete Capture or window controls'}
        foreach($control in $controls){
            $box=$control.Current.BoundingRectangle
            if($box.IsEmpty -or !$bounds.Contains($box)){
                throw "Outside window on $($screen.DeviceName) - $($control.Current.Name) $box in $bounds"
            }
        }
        [pscustomobject]@{Display=$screen.DeviceName; Width=$screen.Bounds.Width; Height=$screen.Bounds.Height;
            Dpi=[VesperWindowCheck]::GetDpiForWindow($handle); Controls=$controls.Count}
    }
    $checks | Format-Table -AutoSize
    $checks | ConvertTo-Json | Set-Content -LiteralPath "$PSScriptRoot\..\runs\Displays-$(Get-Date -Format yyyyMMdd-HHmmss-fff).json"
}
Invoke-VesperReviewButton 'Home'
Invoke-VesperReviewButton 'Record'
Invoke-VesperReviewButton 'Settings'
Invoke-VesperReviewButton 'Stop demo and quit'
Invoke-VesperReviewButton 'Keep open'
Invoke-VesperReviewButton 'Stop demo and quit' -CheckOnly
Invoke-VesperReviewButton 'Return'
Invoke-VesperReviewButton 'Stop demo'
Invoke-VesperReviewButton 'Settings'
Invoke-VesperReviewButton 'Quit demo'
if(!$root.WaitForExit(8000) -or $root.ExitCode -ne 0){throw 'Quit failed'}
$results | ConvertTo-Json | Set-Content -LiteralPath "$PSScriptRoot\..\runs\P23-$(Get-Date -Format yyyyMMdd-HHmmss-fff).json"
$results | Format-Table -AutoSize
if($results | Where-Object {$_.Phase -eq 'Minimised' -and $_.Draws -ne 0}){throw 'Hidden draws detected'}
