param(
 [string]$Executable,
 [switch]$ReducedMotion,
 [switch]$SystemWallpaper,
 [string]$OutputDirectory,
 [string]$DataDirectory,
 [switch]$Preferences,
 [switch]$PreferencesOnActiveDisplays,
 [switch]$PresentationSubmissions,
 [switch]$PackagedPreview,
 [ValidateRange(0, [int]::MaxValue)][int]$StartupRuns = 0,
 [ValidateRange(0, 90)][int]$IdleSeconds = 0,
 [ValidateRange(1, [int]::MaxValue)][int]$ExpectedScreens = 2
)
$ErrorActionPreference = 'Stop'
if ($IdleSeconds -and $StartupRuns) { throw 'Select one startup or idle test per execution' }
if ($Preferences -and ($IdleSeconds -or $StartupRuns -or $DataDirectory)) {
 throw 'Settings validation uses its own isolated profile and host run'
}
if ($PresentationSubmissions -and ($Preferences -or $StartupRuns -or $IdleSeconds -or $DataDirectory)) {
 throw 'Presentation diagnostics use a dedicated private desktop and independent profile'
}
if ($PackagedPreview -and (!$Executable -or !$OutputDirectory -or $DataDirectory -or $SystemWallpaper -or
    $Preferences -or $PreferencesOnActiveDisplays -or $PresentationSubmissions -or $StartupRuns -or $IdleSeconds)) {
 throw 'Packaged preview takes only a disposable output and the isolated package launcher'
}
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$defaultOutput = Join-Path $repo 'artifacts/prismglass-rust-desktop'
if (!$Executable) { $Executable = Join-Path $defaultOutput 'target/debug/prismglass-desktop.exe' }
if (!$OutputDirectory) { $OutputDirectory = $defaultOutput }
$out = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
$exe = (Resolve-Path -LiteralPath $Executable).Path
$suffix=[guid]::NewGuid().ToString('N')
$fixture=Join-Path $out ('isolated-'+$suffix)
$profile=Join-Path $fixture 'profile'
if ($DataDirectory) {
 if ($StartupRuns -or ![IO.Path]::IsPathFullyQualified($DataDirectory)) { throw 'Reused data requires one isolated host run and an absolute test directory' }
 $dataItem = Get-Item -LiteralPath $DataDirectory
 if (!$dataItem.PSIsContainer -or ($dataItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or [IO.Path]::GetDirectoryName($dataItem.FullName) -ne $out) {
  throw 'Reused data directory must be a direct child of the isolated test output'
 }
 $profile=$dataItem.FullName
}
$shortcut=Join-Path $fixture '参数检查.lnk'
$argsOutput=Join-Path $fixture 'shortcut-args.txt'
$trace=Join-Path $out $(if($ReducedMotion){'host-reduced.txt'}else{'host-motion.txt'})
New-Item -ItemType Directory -Path $fixture | Out-Null

# Inspect only pre-defined signals from the synthetic run, not complete output.
function Get-PackagedPreviewReceipt([uint32]$result,[string[]]$lines) {
 $signals=@(foreach($line in $lines) {
  if($line -cmatch '^D3D11 (hardware|WARP) · Direct2D/DirectWrite · DirectComposition$') { 'backend' }
  elseif($line -ceq 'Wallpaper ready: isolated reference') { 'fixture' }
  elseif($line -ceq 'Win32 hit-test replay at owned fixture slot') { 'replay' }
  elseif($line -cmatch '^\d+\.\d+s 桌面揭示完成$') { 'presented' }
 })
 $sequence=$signals -join ','
 if($result -ne 0 -or $sequence -cne 'backend,fixture,presented,replay,fixture,presented') {
  $codes=@([regex]::Matches(($lines -join [Environment]::NewLine),'(?i)\bHRESULT=(0x[0-9a-f]{8})\b') | ForEach-Object {$_.Groups[1].Value} | Select-Object -Unique -First 4)
  $reportedPhases=@(foreach($line in $lines) {
   if($line -cmatch '^PrismGlass: (preview-verify phase=(setup|first-ack|second-ack|replay-slot|replay-input|shutdown) code=[a-z-]+)(?: HRESULT=0x[0-9A-F]{8})?$') {
    $Matches[1]
   }
  })
  $phases=@($reportedPhases | Select-Object -Unique -First 4)
  throw "Packaged preview failed: exit=$result markers=$sequence phases=$($phases -join ',') HRESULT=$($codes -join ',')"
 }
 $backend=@($lines | Where-Object {$_ -cmatch '^D3D11 (hardware|WARP) · Direct2D/DirectWrite · DirectComposition$'})[0]
 [pscustomobject]@{mode='isolated-packaged-preview';backend=$backend;fixtureLoads=2;replayedOwnHwnd=1;presentations=2;capturedScreen=$false;physicalCheck=$false}
}

if (!('PrismGlassIsolatedHost' -as [type])) {
 Add-Type @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
public static class PrismGlassIsolatedHost {
 public sealed class StartupObservation {
  public double FirstMaskMs { get; set; } = double.NaN;
  public double AllMasksMs { get; set; } = double.NaN;
  public double HandoffMs { get; set; } = double.NaN;
  public double MaxPollGapMs { get; set; }
  public bool InitialStaticMask { get; set; }
  public uint ExitCode { get; set; }
 }
 public sealed class IdleSample {
  public double IntervalMs { get; set; }
  public double CpuPercentOfOneLogicalCore { get; set; }
  public long WorkingSetBytes { get; set; }
  public long PrivateBytes { get; set; }
  public double? BusiestGpuEnginePercent { get; set; }
 }
 public sealed class IdleObservation {
  public StartupObservation Startup { get; set; } = new StartupObservation();
  public List<IdleSample> Samples { get; } = new List<IdleSample>();
  public int LogicalCpus { get; set; } = Environment.ProcessorCount;
  public bool GpuCounterAvailable { get; set; }
 }
 delegate bool WindowVisitor(IntPtr window, IntPtr data);
 [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct STARTUP {
  public uint size; public string reserved, desktop, title;
  public uint x,y,xSize,ySize,xCount,yCount,fill,flags;
  public ushort show, reservedCount; public IntPtr reservedBuffer, input, output, error;
 }
 [StructLayout(LayoutKind.Sequential)] struct CHILD {
  public IntPtr process,thread; public uint processId,threadId;
 }
 [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateDesktopW(string name, IntPtr device, IntPtr mode, uint flags, uint access, IntPtr attributes);
 [DllImport("user32.dll",SetLastError=true)] static extern bool CloseDesktop(IntPtr desktop);
 [DllImport("user32.dll",SetLastError=true)] static extern bool EnumDesktopWindows(IntPtr desktop, WindowVisitor visit, IntPtr data);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
 [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr window, uint flags);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr window, StringBuilder text, int capacity);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr window, StringBuilder text, int capacity);
 [DllImport("user32.dll",SetLastError=true)] static extern bool PostMessageW(IntPtr window, uint message, IntPtr wp, IntPtr lp);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool CreateProcessW(string app, StringBuilder command, IntPtr processAttributes, IntPtr threadAttributes, bool inherit, uint flags, IntPtr environment, string cwd, ref STARTUP startup, out CHILD child);
 // Own the launcher and every child before anything begins execution.
 [StructLayout(LayoutKind.Sequential)] struct BasicLimits {
  public long processTime, jobTime; public uint flags; public UIntPtr minWorkingSet,maxWorkingSet;
  public uint active; public UIntPtr affinity; public uint priority,scheduling;
 }
 [StructLayout(LayoutKind.Sequential)] struct IoCounts { public ulong reads,writes,other,readBytes,writtenBytes,otherBytes; }
 [StructLayout(LayoutKind.Sequential)] struct ExtendedLimits {
  public BasicLimits basic; public IoCounts io; public UIntPtr processMemory,jobMemory,peakProcess,peakJob;
 }
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateJobObjectW(IntPtr attributes,string name);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetInformationJobObject(IntPtr job,int info,ref ExtendedLimits limits,uint bytes);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool AssignProcessToJobObject(IntPtr job,IntPtr process);
 [DllImport("kernel32.dll",SetLastError=true)] static extern uint ResumeThread(IntPtr thread);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetHandleInformation(IntPtr handle, uint mask, uint value);
 [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
 [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr process, out uint result);
 [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr process, uint code);
 [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
 [DllImport("pdh.dll",CharSet=CharSet.Unicode)] static extern uint PdhOpenQueryW(string file, IntPtr data, out IntPtr query);
 [DllImport("pdh.dll",CharSet=CharSet.Unicode)] static extern uint PdhAddEnglishCounterW(IntPtr query, string path, IntPtr data, out IntPtr counter);
 [DllImport("pdh.dll")] static extern uint PdhCollectQueryData(IntPtr query);
 [DllImport("pdh.dll")] static extern uint PdhCloseQuery(IntPtr query);
 [DllImport("pdh.dll",CharSet=CharSet.Unicode)] static extern uint PdhGetFormattedCounterArrayW(IntPtr counter, uint format, ref uint bytes, out uint count, IntPtr items);
 [StructLayout(LayoutKind.Sequential)] struct CounterItem {
  public IntPtr name;
  public uint status;
  public double value;
 }

 static double? BusiestGpuEngine(IntPtr query, IntPtr counter, uint pid) {
  if (query==IntPtr.Zero || counter==IntPtr.Zero || PdhCollectQueryData(query)!=0) return null;
  uint bytes=0, count;
  uint required=PdhGetFormattedCounterArrayW(counter,0x200,ref bytes,out count,IntPtr.Zero);
  if (required!=0x800007d2 || bytes==0 || bytes>64*1024*1024) return null;
  IntPtr items=Marshal.AllocHGlobal((int)bytes);
  try {
   if (PdhGetFormattedCounterArrayW(counter,0x200,ref bytes,out count,items)!=0) return null;
   string prefix="pid_"+pid+"_";
   double maximum=0;
   bool providerHadSamples=false;
   int size=Marshal.SizeOf<CounterItem>();
   for (int i=0;i<count;i++) {
    CounterItem sample=Marshal.PtrToStructure<CounterItem>(IntPtr.Add(items,i*size));
    if (sample.status!=0 && sample.status!=1) continue;
    providerHadSamples=true;
    var instance=Marshal.PtrToStringUni(sample.name);
    if (instance!=null && instance.StartsWith(prefix,StringComparison.OrdinalIgnoreCase))
     maximum=Math.Max(maximum,sample.value);
   }
   return providerHadSamples ? maximum : (double?)null;
  } finally { Marshal.FreeHGlobal(items); }
 }

 static double Milliseconds(long earlier, long later) {
  return (later-earlier) * 1000.0 / Stopwatch.Frequency;
 }

 static void ObserveStartup(IntPtr desktop, CHILD child, long request, int screens, StartupObservation result) {
  var masks = new HashSet<IntPtr>();
  var docks = new HashSet<IntPtr>();
  var statusBars = new HashSet<IntPtr>();
  var text = new StringBuilder(96);
  var visibleMasks = 0;
  WindowVisitor inspect = (window, _) => {
   GetWindowThreadProcessId(window, out uint owner);
   if (owner != child.processId || !IsWindowVisible(window)) return true;
   GetClassNameW(window, text, text.Capacity);
   string windowClass = text.ToString();
   if (windowClass == "PrismGlassRustStaticMask") {
    visibleMasks++;
    result.InitialStaticMask = true;
    masks.Add(MonitorFromWindow(window, 2));
   } else if (windowClass == "PrismGlassRustDesktopLayer") {
    GetWindowTextW(window, text, text.Capacity);
    string title = text.ToString();
    if (title == "PrismGlass 正在开启桌面") {
     visibleMasks++;
     masks.Add(MonitorFromWindow(window, 2));
    } else if (title == "PrismGlass Dock") {
     docks.Add(MonitorFromWindow(window, 2));
    } else if (title.StartsWith("PrismGlass 顶栏 ·", StringComparison.Ordinal)) {
     statusBars.Add(MonitorFromWindow(window, 2));
    }
   }
   return true;
  };
  var waited = request;
  while (WaitForSingleObject(child.process, 0) == 258) {
   masks.Clear();
   docks.Clear();
   statusBars.Clear();
   visibleMasks = 0;
   EnumDesktopWindows(desktop, inspect, IntPtr.Zero);
   var now = Stopwatch.GetTimestamp();
   var elapsed = Milliseconds(request, now);
   result.MaxPollGapMs = Math.Max(result.MaxPollGapMs, Milliseconds(waited, now));
   waited = now;
   if (double.IsNaN(result.FirstMaskMs) && visibleMasks != 0) result.FirstMaskMs = elapsed;
   if (double.IsNaN(result.AllMasksMs) && masks.Count == screens) result.AllMasksMs = elapsed;
   if (!double.IsNaN(result.AllMasksMs) && visibleMasks == 0 && docks.Count == screens && statusBars.Count == screens) {
    result.HandoffMs = elapsed;
    return;
   }
   if (elapsed > 20000) break;
   WaitForSingleObject(child.process, 1);
  }
  throw new InvalidOperationException("Did not observe complete startup handoff on " + screens + " display(s). First=" + result.FirstMaskMs + " all masks=" + result.AllMasksMs);
 }

 public static uint Run(string app, string name, string profile, string log, string link, bool reduced, bool systemWallpaper) {
  return RunCore(app, name, profile, log, link, reduced, systemWallpaper, null, 0, null, 0);
 }
 public static uint RunPackagedPreview(string app,string name,string profile,string log) {
  return RunCore(app,name,profile,log,"",true,false,null,0,null,0,null,true,true);
 }
 public static StartupObservation Measure(string app, string name, string profile, string log, bool reduced, bool systemWallpaper, int screens) {
  var result = new StartupObservation();
  result.ExitCode = RunCore(app, name, profile, log, "", reduced, systemWallpaper, result, screens, null, 0);
  return result;
 }
 public static IdleObservation Idle(string app, string name, string profile, string log, bool reduced, bool systemWallpaper, int screens, int seconds) {
  var result=new IdleObservation();
  result.Startup.ExitCode=RunCore(app,name,profile,log,"",reduced,systemWallpaper,result.Startup,screens,result,seconds);
  return result;
 }
 public static uint Preferences(string app, string name, string profile, string log,
     Action<IntPtr, uint> inspect, bool internalOnly = true) {
  return RunCore(app,name,profile,log,"",false,false,null,0,null,0,inspect,internalOnly);
 }
 static void ObserveIdle(CHILD child, IdleObservation report, int seconds) {
  if (WaitForSingleObject(child.process,2500)!=258) throw new InvalidOperationException("Isolated host stopped during idle settling");
  IntPtr query=IntPtr.Zero, counter=IntPtr.Zero;
  try {
   if (PdhOpenQueryW(null,IntPtr.Zero,out query)==0 &&
       PdhAddEnglishCounterW(query,@"\GPU Engine(*)\Utilization Percentage",IntPtr.Zero,out counter)==0)
    PdhCollectQueryData(query);
   using (var process=Process.GetProcessById((int)child.processId)) {
    long before=Stopwatch.GetTimestamp();
    double cpu=process.TotalProcessorTime.TotalMilliseconds;
    for (int i=0;i<seconds;i++) {
     if (WaitForSingleObject(child.process,1000)!=258) throw new InvalidOperationException("Isolated host stopped during idle measurement");
     process.Refresh();
     long now=Stopwatch.GetTimestamp();
     double elapsed=Milliseconds(before,now);
     double cpuNow=process.TotalProcessorTime.TotalMilliseconds;
     var gpu=BusiestGpuEngine(query,counter,child.processId);
     report.GpuCounterAvailable|=gpu.HasValue;
     report.Samples.Add(new IdleSample {
      IntervalMs=elapsed, CpuPercentOfOneLogicalCore=(cpuNow-cpu)*100/elapsed,
      WorkingSetBytes=process.WorkingSet64, PrivateBytes=process.PrivateMemorySize64,
      BusiestGpuEnginePercent=gpu
     });
     before=now;
     cpu=cpuNow;
    }
   }
  } finally { if (query!=IntPtr.Zero) PdhCloseQuery(query); }
 }
 public static IntPtr FindOwned(IntPtr desktop, uint process, string windowClass, string caption, bool captionPrefix = false) {
  IntPtr found=IntPtr.Zero;
  var title=new StringBuilder(96);
  WindowVisitor inspect=(window, unused) => {
   GetWindowThreadProcessId(window,out uint pid);
   if (pid!=process) return true;
   GetClassNameW(window,title,title.Capacity);
   if (!title.ToString().StartsWith(windowClass,StringComparison.Ordinal)) return true;
   if (!string.IsNullOrEmpty(caption)) {
    GetWindowTextW(window,title,title.Capacity);
    if (captionPrefix ? !title.ToString().StartsWith(caption,StringComparison.Ordinal) : title.ToString()!=caption) return true;
   }
   found=window;
   return false;
  };
  EnumDesktopWindows(desktop,inspect,IntPtr.Zero);
  return found;
 }
 static void CloseMeasuredHost(IntPtr desktop, uint process) {
  IntPtr owner=FindOwned(desktop,process,"PrismGlassRustDesktopHost-",null);
  if (owner==IntPtr.Zero || !PostMessageW(owner,0x10,IntPtr.Zero,IntPtr.Zero))
   throw new InvalidOperationException("The measured desktop host could not be closed normally");
 }
 static uint RunCore(string app, string name, string profile, string log, string link,
   bool reduced, bool systemWallpaper, StartupObservation observation, int screens, IdleObservation idle, int idleSeconds,
   Action<IntPtr, uint> inspect = null, bool internalOnly = true, bool previewOnly = false) {
  var desktop=CreateDesktopW(name,IntPtr.Zero,IntPtr.Zero,0,0xc3,IntPtr.Zero);
  if (desktop==IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(),"CreateDesktopW");
  CHILD child=default;
  IntPtr job=IntPtr.Zero;
  try {
   if (previewOnly) {
    job=CreateJobObjectW(IntPtr.Zero,null);
    if(job==IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(),"CreateJobObjectW");
    var limits=new ExtendedLimits();limits.basic.flags=0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    if(!SetInformationJobObject(job,9,ref limits,(uint)Marshal.SizeOf<ExtendedLimits>()))
     throw new Win32Exception(Marshal.GetLastWin32Error(),"SetInformationJobObject");
   }
   using (var file=new FileStream(log,FileMode.Create,FileAccess.Write,FileShare.ReadWrite)) {
    var stream=file.SafeFileHandle.DangerousGetHandle();
    if (!SetHandleInformation(stream,1,1)) throw new Win32Exception(Marshal.GetLastWin32Error(),"SetHandleInformation");
    var info=new STARTUP{size=(uint)Marshal.SizeOf<STARTUP>(),desktop=name,flags=0x100,output=stream,error=stream};
    var mode=previewOnly?"--verify-window ":inspect!=null?(internalOnly?"--monitor internal ":""):idle==null?"--verify-host ":"";
    var args=new StringBuilder("\""+app+"\" "+mode+"--data-dir \""+profile+"\""+
      (string.IsNullOrEmpty(link)?"":" --verify-shortcut \""+link+"\"")+
      (reduced?" --reduced-motion":"")+(systemWallpaper?"":" --fixture-wallpaper"));
    var request = Stopwatch.GetTimestamp();
    if (!CreateProcessW(app,args,IntPtr.Zero,IntPtr.Zero,true,previewOnly?0x08000004u:0x08000000u,IntPtr.Zero,Path.GetDirectoryName(app),ref info,out child)) throw new Win32Exception(Marshal.GetLastWin32Error(),"CreateProcessW");
    if(previewOnly) {
     if(!AssignProcessToJobObject(job,child.process)) throw new Win32Exception(Marshal.GetLastWin32Error(),"AssignProcessToJobObject");
     if(ResumeThread(child.thread)==uint.MaxValue) throw new Win32Exception(Marshal.GetLastWin32Error(),"ResumeThread");
    }
    Console.WriteLine("PrismGlassDesktopStarted " + DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + " " + child.processId);
    Console.Out.Flush();
    if (observation != null) ObserveStartup(desktop, child, request, screens, observation);
    if (idle!=null) {
     ObserveIdle(child,idle,idleSeconds);
     CloseMeasuredHost(desktop,child.processId);
    }
    if (inspect!=null) {
     inspect(desktop,child.processId);
     CloseMeasuredHost(desktop,child.processId);
    }
    if (WaitForSingleObject(child.process,20000)!=0) {
     TerminateProcess(child.process,124);
     WaitForSingleObject(child.process,3000);
     throw new TimeoutException("Isolated host did not stop");
    }
    Console.WriteLine("PrismGlassDesktopExited " + DateTimeOffset.UtcNow.ToUnixTimeMilliseconds());
    Console.Out.Flush();
    uint status;
    if (!GetExitCodeProcess(child.process,out status)) throw new Win32Exception();
    return status;
   }
  } catch {
   if (child.process!=IntPtr.Zero && WaitForSingleObject(child.process,0)==258) {
    TerminateProcess(child.process,124);
    WaitForSingleObject(child.process,3000);
   }
   throw;
  } finally {
   if (job!=IntPtr.Zero) CloseHandle(job);
   if (child.thread!=IntPtr.Zero) CloseHandle(child.thread);
   if (child.process!=IntPtr.Zero) CloseHandle(child.process);
   CloseDesktop(desktop);
  }
 }
}
'@
}
try {
 if ($PackagedPreview) {
  if ([IO.Path]::GetFileName($exe) -cne 'prismglass-desktop-launcher.exe') {throw 'Use the intact Desktop package launcher'}
  $previewLog=Join-Path $fixture 'synthetic-preview.log'
  $result=[PrismGlassIsolatedHost]::RunPackagedPreview($exe,('PrismGlassPreview-'+$suffix),$profile,$previewLog)
  $lines=@(Get-Content -LiteralPath $previewLog -Encoding utf8)
  Get-PackagedPreviewReceipt $result $lines
  return
 }
 if ($PresentationSubmissions) {
  . (Join-Path $PSScriptRoot 'IsolatedPresentationFixture.ps1')
  return
 }
 if ($Preferences) {
  . (Join-Path $PSScriptRoot 'PreferencesFixture.ps1')
  return
 }
 if ($IdleSeconds) {
  $log = Join-Path $out 'idle-host.txt'
  $measurement = [PrismGlassIsolatedHost]::Idle($exe, ('PrismGlassIdleTest-'+$suffix),
     $profile, $log, $ReducedMotion.IsPresent, $SystemWallpaper.IsPresent, $ExpectedScreens, $IdleSeconds)
  if ($measurement.Startup.ExitCode) { throw "Idle fixture exited with $($measurement.Startup.ExitCode). See $log" }
  $samples = @($measurement.Samples)
  function Summary([double[]]$Values) {
   if (!$Values.Count) { return $null }
   $orderedValues = @($Values | Sort-Object)
   return [ordered]@{
    p50=[math]::Round($orderedValues[[int][math]::Ceiling($orderedValues.Count*0.5)-1],3)
    p95=[math]::Round($orderedValues[[int][math]::Ceiling($orderedValues.Count*0.95)-1],3)
    maximum=[math]::Round($orderedValues[-1],3)
   }
  }
  $report = [ordered]@{
   build=(& $exe --build-info | ConvertFrom-Json)
   monitors=$ExpectedScreens
   sampleCount=$samples.Count
   sampleWindowSeconds=[math]::Round(($samples.IntervalMs | Measure-Object -Sum).Sum/1000,3)
   logicalCpus=$measurement.LogicalCpus
   foregroundPresentationMeasured=$false
   observation='Normal desktop host on a dedicated, unswitched Win32 desktop, 2500 ms settling after the masks are removed, then >=1 s per sample.'
   cpu='Host process only. CPU time divided by elapsed wall time. Percent of one logical CPU is not percent of the whole machine.'
   gpu='PdhAddEnglishCounterW GPU Engine. Maximum across valid engine instances belonging to the host PID for each sample. Null means unavailable. A valid provider with no instances for the PID yields zero.'
   gpuCounterAvailable=$measurement.GpuCounterAvailable
   cpuPercentOfOneLogicalCpu=(Summary $samples.CpuPercentOfOneLogicalCore)
   cpuPercentOfMachine=(Summary @($samples | ForEach-Object {$_.CpuPercentOfOneLogicalCore/$measurement.LogicalCpus}))
   workingSetMiB=(Summary @($samples | ForEach-Object {$_.WorkingSetBytes/1MB}))
   privateMiB=(Summary @($samples | ForEach-Object {$_.PrivateBytes/1MB}))
   busiestGpuEnginePercent=(Summary @($samples | ForEach-Object {$_.BusiestGpuEnginePercent} | Where-Object { $null -ne $_ }))
   finalProcessExitVerified=$true
   startup=$measurement.Startup
   samples=$samples
  }
  $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $out 'idle-metrics.json') -Encoding utf8
  $report | Select-Object -First 1 | ForEach-Object { [pscustomobject]$_ } | Select-Object sampleCount,cpuPercentOfOneLogicalCpu,busiestGpuEnginePercent,workingSetMiB,privateMiB
  return
 }
 if ($StartupRuns -gt 0) {
  $measurements = [Collections.Generic.List[object]]::new()
  $submissions = [Collections.Generic.List[object]]::new()
  $logs = Join-Path $out 'startup-host-logs'
  New-Item -ItemType Directory -Path $logs -Force | Out-Null
  $initialLog = Join-Path $logs 'retained-initialization.txt'
  $status = [PrismGlassIsolatedHost]::Run($exe, ('PrismGlassHostTest-'+[guid]::NewGuid().ToString('N')),
     $profile, $initialLog, '', $ReducedMotion.IsPresent, $SystemWallpaper.IsPresent)
  if ($status -or @(Get-ChildItem -LiteralPath $profile -Filter 'dock-*.json').Count -ne $ExpectedScreens) {
   throw "Could not create retained independent configuration. See $initialLog"
  }
  foreach ($scenario in 'empty-profile', 'retained-profile') {
   foreach ($number in 1..$StartupRuns) {
    $activeProfile = if ($scenario -eq 'empty-profile') { Join-Path $fixture "empty-$number" } else { $profile }
    $sampleLog = Join-Path $logs "$scenario-$number.txt"
    $sample = [PrismGlassIsolatedHost]::Measure($exe, ('PrismGlassHostTest-'+[guid]::NewGuid().ToString('N')),
      $activeProfile, $sampleLog, $ReducedMotion.IsPresent, $SystemWallpaper.IsPresent, $ExpectedScreens)
    $hostReport = Get-Content -LiteralPath $sampleLog -Raw -Encoding utf8
    if ($sample.ExitCode -or $hostReport -notmatch 'All native surfaces interactive' -or
        $hostReport -notmatch 'Dock click replayed the normal display handoff') {
     throw "Startup observation failed in $scenario run $number. See $sampleLog"
    }
    $firstStartup = ($hostReport -split 'All native surfaces interactive',2)[0]
    $intervalPattern = 'Display (?<display>[0-9a-f]+) · submission intervals n=(?<n>\d+) p50=(?<p50>[0-9.]+) ms p95=(?<p95>[0-9.]+) ms p99=(?<p99>[0-9.]+) ms ≥33.33ms=(?<long>\d+)'
    foreach ($match in [regex]::Matches($firstStartup,$intervalPattern)) {
     $submissions.Add([pscustomobject][ordered]@{
      scenario=$scenario
      run=$number
      display=$match.Groups['display'].Value
      count=[int]$match.Groups['n'].Value
      p50Ms=[double]$match.Groups['p50'].Value
      p95Ms=[double]$match.Groups['p95'].Value
      p99Ms=[double]$match.Groups['p99'].Value
      atLeast33_33Ms=[int]$match.Groups['long'].Value
     })
    }
    $measurements.Add([pscustomobject][ordered]@{
     scenario=$scenario
     run=$number
     firstVisibleMaskMs=[math]::Round($sample.FirstMaskMs, 3)
     allMasksVisibleMs=[math]::Round($sample.AllMasksMs, 3)
     allScreensHandoffMs=[math]::Round($sample.HandoffMs, 3)
     maxObservationGapMs=[math]::Round($sample.MaxPollGapMs, 3)
     initialStaticMask=$sample.InitialStaticMask
    })
   }
  }
  $summary = [ordered]@{}
  foreach ($scenario in 'empty-profile', 'retained-profile') {
   $cases = @($measurements | Where-Object scenario -eq $scenario)
   $quantiles = [ordered]@{ count=$cases.Count }
   foreach ($metric in 'firstVisibleMaskMs', 'allMasksVisibleMs', 'allScreensHandoffMs') {
    $orderedValues = @($cases.$metric | Sort-Object)
    $quantiles[$metric] = [ordered]@{
     p50=$orderedValues[[int][math]::Ceiling($cases.Count * 0.50) - 1]
     p95=$orderedValues[[int][math]::Ceiling($cases.Count * 0.95) - 1]
    }
   }
   $summary[$scenario] = $quantiles
  }
  $identity = & $exe --build-info | ConvertFrom-Json
  $report = [pscustomobject][ordered]@{
   build=$identity
   monitors=$ExpectedScreens
   systemWallpaper=$SystemWallpaper.IsPresent
   reducedMotion=$ReducedMotion.IsPresent
   quantileMethod='nearest rank'
   measurement='QPC from CreateProcessW request to HWND visibility on the unswitched test desktop. Handoff means all observed masks removed and Dock and full workbench bar windows visible on both displays. Each stopped host also verified ready handoff and native Dock and bar input routes.'
   physicalPresentationMeasured=$false
   submissionTiming='Per screen, elapsed CPU/QPC time between successive startup submissions. The two monitors share the host loop. These samples do not measure DWM output frames.'
   submissionIntervals=$submissions
   finalProcessExitVerified=$true
   scenarios=$summary
   runs=$measurements
  }
  $measurements | Export-Csv -LiteralPath (Join-Path $out 'startup-metrics.csv') -NoTypeInformation
  if ($submissions.Count) {
   $submissions | Export-Csv -LiteralPath (Join-Path $out 'startup-submission-intervals.csv') -NoTypeInformation
  }
  $report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $out 'startup-metrics.json') -Encoding utf8
  $summary | ConvertTo-Json -Depth 4
  return
 }
 $capture=Join-Path $fixture 'ArgsCapture.exe'
 $source=Join-Path $fixture 'ArgsCapture.cs'
 @'
using System;
using System.IO;
using System.Linq;
using System.Windows.Forms;
public static class ArgsCapture {
 [STAThread] public static void Main(string[] args) {
  File.WriteAllLines(args[0], new[] { Environment.CurrentDirectory }.Concat(args.Skip(1)));
  using (var first=new Form {Text="PrismGlass running fixture A", ShowInTaskbar=true})
  using (var second=new Form {Text="PrismGlass running fixture B", ShowInTaskbar=true})
  using (var timeout=new Timer {Interval=3000}) {
   first.Shown+=(sender, eventArgs)=>{second.Show();timeout.Start();};
   timeout.Tick+=(sender, eventArgs)=>first.Close();
   Application.Run(first);
  }
 }
}
'@ | Set-Content -LiteralPath $source -Encoding utf8
 $compiler=Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
 & $compiler /nologo /target:winexe /reference:System.Windows.Forms.dll "/out:$capture" $source
 if($LASTEXITCODE){throw 'Could not compile shortcut argument fixture'}
 $shell=New-Object -ComObject WScript.Shell
 $link=$shell.CreateShortcut($shortcut)
 $link.TargetPath=$capture
 $link.WorkingDirectory=$fixture
 $link.Arguments='"'+$argsOutput+'" "one argument" "含空格的 参数" tail'
 $link.Save()
 $status=[PrismGlassIsolatedHost]::Run($exe,('PrismGlassHostTest-'+$suffix),$profile,$trace,$shortcut,$ReducedMotion.IsPresent,$SystemWallpaper.IsPresent)
 $result=Get-Content -LiteralPath $trace -Raw -Encoding utf8
 $result
 if ($status -or $result -notmatch 'Dock click replayed the normal display handoff') { throw "Isolated desktop test failed with return code $status" }
 $deadline=(Get-Date).AddSeconds(3)
 while (!(Test-Path -LiteralPath $argsOutput) -and (Get-Date) -lt $deadline) {
  Start-Sleep -Milliseconds 40
 }
 $actual=Get-Content -LiteralPath $argsOutput -Encoding utf8
 $expected=@($fixture,'one argument','含空格的 参数','tail')
 if (($actual -join '|') -ne ($expected -join '|')) {throw 'Pinned shortcut lost arguments or its working directory'}
 'Pinned shortcut · three exact arguments and working directory preserved' | Tee-Object -Append -FilePath $trace
 if ($env:PRISMGLASS_APP_CENTER_CAPTURE_DIR) {
  $restartTrace = Join-Path $out 'host-app-center-restart.txt'
  $previousRestart = $env:PRISMGLASS_APP_CENTER_VERIFY_RESTART
  try {
   $env:PRISMGLASS_APP_CENTER_VERIFY_RESTART = '1'
   $restart = [PrismGlassIsolatedHost]::Run($exe, ('PrismGlassHostTest-'+[guid]::NewGuid().ToString('N')), $profile, $restartTrace, $shortcut, $ReducedMotion.IsPresent, $SystemWallpaper.IsPresent)
   $restartResult = Get-Content -LiteralPath $restartTrace -Raw -Encoding utf8
   $restartResult
   if ($restart -or $restartResult -notmatch 'App Center restart · native search found the saved group' -or $restartResult -notmatch 'Dock persisted · exact dropped shortcut visible') {
    throw "The app center and Dock did not restore the same test profile after restarting, return code $restart"
   }
  }
  finally {
   if ($null -eq $previousRestart) { Remove-Item Env:PRISMGLASS_APP_CENTER_VERIFY_RESTART -ErrorAction SilentlyContinue }
   else { $env:PRISMGLASS_APP_CENTER_VERIFY_RESTART = $previousRestart }
  }
 }
}
finally {
 $resolved=(Resolve-Path -LiteralPath $fixture).Path
 if ((Split-Path -Parent $resolved) -ne $out -or (Split-Path -Leaf $resolved) -notmatch '^isolated-[0-9a-f]{32}$') {
  throw 'Unexpected isolated host test path'
 }
 if ($capture) {
  foreach ($process in Get-Process -Name ArgsCapture -ErrorAction SilentlyContinue) {
   if ($process.Path -eq $capture) { [void]$process.WaitForExit(4000) }
  }
 }
 Remove-Item -LiteralPath $resolved -Recurse -Force
}
