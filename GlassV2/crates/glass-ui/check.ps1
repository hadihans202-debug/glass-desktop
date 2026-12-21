param([switch]$Live)
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$out="$root/target/ui"
Add-Type -AssemblyName System.Drawing
if(!$Live){
 foreach($kind in 'Bar','Popup','Panel','Overlay'){
 foreach($scale in 100,125,150,200){
 $name="$out/$kind-$scale"
 $data=[IO.File]::ReadAllBytes("$name.bgra")
 $w=192*$scale/100
 $h=48*$scale/100
 if($data.Length -ne $w*$h*4){throw 'Wrong dimensions'}
 $bmp=[Drawing.Bitmap]::new($w,$h,[Drawing.Imaging.PixelFormat]::Format32bppPArgb)
 try{
 $lock=$bmp.LockBits([Drawing.Rectangle]::new(0,0,$w,$h),[Drawing.Imaging.ImageLockMode]::WriteOnly,$bmp.PixelFormat)
 try{[Runtime.InteropServices.Marshal]::Copy($data,0,$lock.Scan0,$data.Length)}finally{$bmp.UnlockBits($lock)}
 $bmp.Save("$name.png",[Drawing.Imaging.ImageFormat]::Png)
 }finally{$bmp.Dispose()}
 }
 }
 return
}
Add-Type -ReferencedAssemblies System.Console,System.Drawing.Common,System.Drawing.Primitives,System.Runtime.InteropServices,System.Diagnostics.Process,System.Threading.Thread,System.ComponentModel.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus -TypeDefinition @'
using System;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Diagnostics;
using System.Threading;
public class ChartCheck{
 [DllImport("user32")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
 [DllImport("user32")] static extern int GetSystemMetrics(int i);
 [DllImport("user32")] static extern IntPtr GetForegroundWindow();
 [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h,out int id);
 [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32")] static extern bool GetWindowRect(IntPtr h,[Out]int[] r);
 [DllImport("user32")] static extern bool SystemParametersInfoW(uint a,uint b,[Out]int[] r,uint f);
 delegate bool Callback(IntPtr h,IntPtr p);
 [DllImport("user32")] static extern bool EnumWindows(Callback cb,IntPtr p);
 public static string Area(){
 var rect=new int[4];
 if(!SystemParametersInfoW(48,0,rect,0))throw new Exception("No work area");
 return string.Join(",",rect);
 }
 static IntPtr Check(int x,int bg,int panel){
 int active;
 GetWindowThreadProcessId(GetForegroundWindow(),out active);
 if(active==bg||active==panel)throw new Exception("Activation");
 IntPtr host=IntPtr.Zero;
 bool ok=false;
 EnumWindows((h,p)=>{
 if(!IsWindowVisible(h))return true;
 int id;
 GetWindowThreadProcessId(h,out id);
 var r=new int[4];
 if(!GetWindowRect(h,r))return false;
 if(id==bg){
 ok=r[0]==x&&r[1]==110&&r[2]==x+512&&r[3]==290;
 return false;
 }
 if(id==panel&&r[0]==x+64&&r[1]==152&&r[2]==x+448&&r[3]==248){
 host=h;
 return true;
 }
 return r[2]<=x||r[0]>=x+512||r[3]<=110||r[1]>=290;
 },IntPtr.Zero);
 return ok?host:IntPtr.Zero;
 }
 public static void Observe(int bg,int panel,string output){
 int x=(GetSystemMetrics(0)-512)/2;
 var last=IntPtr.Zero;
 var clock=Stopwatch.StartNew();
 int count=0;
 while(clock.ElapsedMilliseconds<9200&&count<4){
 Thread.Sleep(30);
 var current=Check(x,bg,panel);
 if(current==IntPtr.Zero||current==last)continue;
 Thread.Sleep(180);
 if(Check(x,bg,panel)!=current)continue;
 using(var b=new Bitmap(512,180))
 using(var g=Graphics.FromImage(b)){
 g.CopyFromScreen(x,110,0,0,b.Size);
 if(Check(x,bg,panel)!=current||b.GetPixel(0,2).R!=20||b.GetPixel(511,178).R!=20)continue;
 Color mark=b.GetPixel(112,90);
 if(Math.Abs(mark.R-18)>5||Math.Abs(mark.G-52)>5||Math.Abs(mark.B-70)>5)continue;
 int ink=0;
 for(int i=160;i<408;i++)for(int j=64;j<116;j++){
 var c=b.GetPixel(i,j);
 if(c.R>220&&c.G>220&&c.B>220)ink++;
 }
 if(ink<100)continue;
 b.Save(output+"/live-"+count+".png",System.Drawing.Imaging.ImageFormat.Png);
 Console.WriteLine("Host "+count+" text pixels "+ink);
 last=current;
 count++;
 }
 }
 if(count!=4)throw new Exception("Incomplete synthetic chart run");
 }
}
'@
$old=[ChartCheck]::SetThreadDpiAwarenessContext([IntPtr](-4))
try{
 $area=[ChartCheck]::Area()
 $bg=Start-Process "$root/target/s2/release/s2.exe" -ArgumentList '--preview scene' -WindowStyle Hidden -PassThru
 Start-Sleep -Milliseconds 600
 if($bg.HasExited){throw 'Chart failed'}
 $p=Start-Process "$root/target/debug/examples/preview.exe" -ArgumentList '--live' -WindowStyle Hidden -PassThru
 [ChartCheck]::Observe($bg.Id,$p.Id,$out)
}finally{
 foreach($proc in @($p,$bg)){if($proc){[void]$proc.WaitForExit(13000)}}
 $after=[ChartCheck]::Area()
 [void][ChartCheck]::SetThreadDpiAwarenessContext($old)
}
if($p.ExitCode -ne 0 -or $bg.ExitCode -ne 0 -or $area -ne $after){throw 'Exit or work area check failed'}
'All hosts closed, work area unchanged'