# Opt-in interactive probe. Use a disposable PowerShell process with taskbar labels enabled.
# Only UI Automation rectangles of the tagged sample button, no screenshots.
Set-Location (Split-Path -Parent $PSScriptRoot)
$env:SKYLEAF_NEW_WINDOW='1'
$env:SKYLEAF_NO_TRAY='1'

Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class OwnFrame{
 [DllImport("user32.dll")] public static extern IntPtr GetPropW(IntPtr h,[MarshalAs(UnmanagedType.LPWStr)] string n);
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h,uint m,int w,int l);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr h, int i);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr p,IntPtr after,string c,string t);
 [DllImport("user32.dll")] public static extern int GetWindowTextW(IntPtr h,[MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder b,int n);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
 public static IntPtr Ours(uint id,string c){
    IntPtr h=IntPtr.Zero;uint p;
    while((h=FindWindowExW(IntPtr.Zero,h,c,null))!=IntPtr.Zero){GetWindowThreadProcessId(h,out p); if(p==id)return h;}
    return IntPtr.Zero;
 }
 public static string Name(IntPtr h){var name=new System.Text.StringBuilder(300);GetWindowTextW(h,name,300);return name.ToString();}
 public static void Click(IntPtr h,uint id,int tab){
    uint p; GetWindowThreadProcessId(h,out p);if(p!=id)throw new Exception("stale window");
    double s=GetDpiForWindow(h)/96.0;
    int l=((int)(21*s)<<16)+(int)((128+184*tab)*s);
    PostMessageW(h,0x200,0,l);PostMessageW(h,0x201,1,l);PostMessageW(h,0x202,0,l);
 }
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr a,int x,int y,int w,int ht,int flags);

 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c,string t);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr h);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int n);
 [DllImport("dwmapi.dll")] public static extern int DwmSetWindowAttribute(IntPtr h,int a,ref int v,int s);
}
'@
$null=[OwnFrame]::SetThreadDpiAwarenessContext([IntPtr](-4))
$bar=[System.Windows.Automation.AutomationElement]::FromHandle([OwnFrame]::FindWindowW("Shell_TrayWnd",$null))
$cond=New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Button)
function Find-OwnButton {
 $items=$bar.FindAll([System.Windows.Automation.TreeScope]::Descendants,$cond)
 foreach($a in $items){
  if($a.Current.Name.Contains($tag)){ return $a }
 }
}
function Wait-Probe([int]$ms){$w=[Diagnostics.Stopwatch]::StartNew();while($w.ElapsedMilliseconds -lt $ms){[Windows.Forms.Application]::DoEvents();Start-Sleep -Milliseconds 16}}

$ErrorActionPreference='Stop'
$tag="SLTest$PID$([Guid]::NewGuid().ToString('N').Substring(0,5))"
$dir=Join-Path $PWD "target/lab/$tag"
$null=New-Item -ItemType Directory "$dir/Skyleaf" -Force
[IO.File]::WriteAllText("$dir/Skyleaf/settings.txt","updates=0"+[char]10+"recent=0"+[char]10+"theme=light"+[char]10)
Copy-Item -LiteralPath 'tools/test-sheet/route.txt' -Destination "$dir/$tag.txt"
Copy-Item -LiteralPath 'tools/test-sheet/guide.pdf' -Destination "$dir/$tag.pdf"
$env:APPDATA=$dir;$env:LOCALAPPDATA=$dir;$env:SKYLEAF_IPC=$tag
$exe=(Resolve-Path 'target/release/skyleaf.exe').Path
$si=[Diagnostics.ProcessStartInfo]::new($exe, """$dir\$tag.txt"" ""$dir\$tag.pdf""")
$si.UseShellExecute=$false
$old=[OwnFrame]::GetForegroundWindow()
$p=[Diagnostics.Process]::Start($si)
$kid=$null;$n=[IntPtr]::Zero;$r=[IntPtr]::Zero
try{
 Wait-Probe 1300
 $proc=Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id) AND Name='skyleaf.exe'"|Where-Object {$_.ExecutablePath -eq $exe}|Select-Object -First 1
 if(!$proc){throw 'No paired test worker'}
 $kid=[Diagnostics.Process]::GetProcessById($proc.ProcessId)
 if($kid.MainModule.FileName -ne $exe){throw 'Unexpected image'}
 $n=[OwnFrame]::Ours($p.Id,"SkyleafNote")
 $r=[OwnFrame]::Ours($kid.Id,"Zed::Window")
 if(!$n.ToInt64() -or !$r.ToInt64()){throw 'No test hosts'}
 Write-Output "owner $([OwnFrame]::GetWindowLongW($n,-20)), guest $([OwnFrame]::GetWindowLongW($r,-20)), caption $([OwnFrame]::Name($n))"
 $b=Find-OwnButton
 if(!$b){throw 'Missing tagged test button'}
 $base=$b.Current.BoundingRectangle.ToString()
 $base
 $rects=@{};$changes=0;$samples=0
 foreach($i in 0..11){
    $toNote=($i%2 -eq 0)
    if($toNote){$last=$r;$id=$kid.Id;$tab=0}else{$last=$n;$id=$p.Id;$tab=1}
    [OwnFrame]::Click($last,$id,$tab)
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while($timer.ElapsedMilliseconds -lt 260){
        try{$rect=$b.Current.BoundingRectangle.ToString()}catch{$rect='unavailable'}
        $rects[$rect]=1+$rects[$rect];$samples++
        Start-Sleep -Milliseconds 14
    }
    $title=[OwnFrame]::Name($n)
    $front=([OwnFrame]::GetPropW($n,'Skyleaf.Parked.1') -eq [IntPtr]::Zero)
    if($front -ne $toNote -or !$title.Contains($tag) -or !$title.Contains($(if($toNote){'.txt'}else{'.pdf'}))){Write-Output "unexpected $i note=$front title=$title";break}
    $changes++
 }
 "changes=$changes samples=$samples"
 $rects.GetEnumerator()|ForEach-Object {"$($_.Key) - $($_.Value)"}
 $last=Find-OwnButton
 if($last){"Final $($last.Current.BoundingRectangle.ToString())"}
 if ($changes -ne 12 -or $rects.Count -ne 1 -or !$rects.ContainsKey($base)){throw 'Taskbar button moved'}
}finally{
 $foreground=[OwnFrame]::GetForegroundWindow()
 if(($n -eq $foreground -or $r -eq $foreground) -and $old.ToInt64()){$null=[OwnFrame]::SetForegroundWindow($old)}
 if($n.ToInt64() -and !$p.HasExited){$null=[OwnFrame]::PostMessageW($n,16,0,0)}
 if(!$p.WaitForExit(1450) -and $p.MainModule.FileName -eq $exe){$p.Kill()}
 if($kid -and !$kid.WaitForExit(600) -and $kid.MainModule.FileName -eq $exe){$kid.Kill()}
}
