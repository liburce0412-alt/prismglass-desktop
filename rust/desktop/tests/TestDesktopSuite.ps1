# Run the standard Rust desktop harnesses without showing even a transient
# selection overlay or a component on the user's active Windows desktop.
param(
    [Parameter(Mandatory)][string]$TargetDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$Toolchain='stable-x86_64-pc-windows-gnu'
)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$target=[IO.Path]::GetFullPath($TargetDirectory)
$out=[IO.Directory]::CreateDirectory([IO.Path]::GetFullPath($OutputDirectory)).FullName
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.ComponentModel;
using System.Text;
public static class DesktopSuite {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct Startup {
        public uint size;
        public string reserved,desktop,title;
        public uint x,y,w,h,cols,rows,fill,flags;
        public ushort show,reservedCount;
        public IntPtr reservedBuffer,input,output,error;
    }
    [StructLayout(LayoutKind.Sequential)] struct Child {
        public IntPtr process,thread;
        public uint processId,threadId;
    }
    [DllImport("user32.dll", CharSet=CharSet.Unicode,SetLastError=true)]
    static extern IntPtr CreateDesktopW(string name,IntPtr device,IntPtr mode,uint flags,uint access,IntPtr attributes);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode,SetLastError=true)]
    static extern bool CreateProcessW(string app,StringBuilder command,IntPtr processAttributes,IntPtr threadAttributes,
        bool inherit,uint flags,IntPtr env,string cwd,ref Startup start,out Child child);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr h,uint ms);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr h,out uint exit);
    [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr h,uint code);

    public static uint Test(string exe,string root,string log) {
        var name="PrismGlassTests-"+Guid.NewGuid().ToString("N");
        var desktop=CreateDesktopW(name,IntPtr.Zero,IntPtr.Zero,0,0xc3,IntPtr.Zero);
        if(desktop==IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(),"CreateDesktopW");
        try {
            using var file=new FileStream(log,FileMode.Create,FileAccess.Write,FileShare.Read|FileShare.Inheritable);
            using var input=new FileStream("NUL",FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Inheritable);
            var start=new Startup { size=(uint)Marshal.SizeOf<Startup>(),desktop=name,flags=0x100,
                output=file.SafeFileHandle.DangerousGetHandle(), error=file.SafeFileHandle.DangerousGetHandle(),
                input=input.SafeFileHandle.DangerousGetHandle() };
            var command=new StringBuilder("\""+exe+"\" --test-threads=1");
            if(!CreateProcessW(exe,command,IntPtr.Zero,IntPtr.Zero,true,0x08000000,IntPtr.Zero,root,ref start,out var child))
                throw new Win32Exception(Marshal.GetLastWin32Error(),"CreateProcessW");
            CloseHandle(child.thread);
            try {
                if (WaitForSingleObject(child.process,150000)!=0){
                    TerminateProcess(child.process,2);
                    WaitForSingleObject(child.process,5000);
                    throw new TimeoutException("Test harness timed out, inspect "+log);
                }
                if (!GetExitCodeProcess(child.process,out uint code))throw new InvalidOperationException("Missing test status");
                return code;
            }finally{ CloseHandle(child.process); }
        }finally{ CloseDesktop(desktop); }
    }
}
'@
Push-Location -LiteralPath $repo
try{
    $packages='desktop','display','widgets','shelf','weather','launch'
    $selection=foreach($package in $packages) { '-p'; "prismglass-$package" }
    $messages=cargo "+$Toolchain" test --offline --locked --no-run --target-dir $target --message-format json @selection
    if($LASTEXITCODE) {
        $messages | ConvertFrom-Json | ForEach-Object {if($_.message.rendered){$_.message.rendered}}
        throw 'Desktop suite did not compile'
    }
    $harnesses=$messages | ConvertFrom-Json | Where-Object {
        $_.reason -eq 'compiler-artifact' -and $_.executable -and $_.profile.test -and $_.target.name -notlike '*companion*'
    }
    $summary=@()
    foreach($h in $harnesses){
        $name=$h.target.name
        $exe=Get-Item -LiteralPath $h.executable
        if($exe.Directory.FullName -ne (Join-Path $target 'debug/deps') -or $exe.Extension -ne '.exe' -or $exe.LinkType -or
           $name -notmatch '^(prismglass[-_][a-z_-]+|legacy_dock|(?:shelf|widgets|weather)-probe)$') {throw 'Unexpected test harness'}
        $file=Join-Path $out "$name.txt"
        $code=[DesktopSuite]::Test($exe.FullName,(Split-Path $h.manifest_path),$file)
        $result=Get-Content -LiteralPath $file -Raw
        if($code -ne 0 -or $result -notmatch 'test result: ok\. (\d+) passed; 0 failed; (\d+) ignored') {
            Get-Content -LiteralPath $file -Tail 20 | ForEach-Object {$_.Substring(0,[Math]::Min(200,$_.Length))}
            throw "Failed desktop harness $name"
        }
        $summary+=[ordered]@{name=$name;passed=[int]$Matches[1];ignored=[int]$Matches[2];log="$name.txt"}
        "$name  $($Matches[1]) passed, $($Matches[2]) ignored"
        ConvertTo-Json -InputObject $summary -Depth 5 | Set-Content -LiteralPath (Join-Path $out 'suite.json') -Encoding utf8NoBOM
    }
    foreach($package in $packages){
        if(!($summary | Where-Object { ($_.name -replace '_','-') -eq "prismglass-$package" })){throw "Missing package $package"}
    }
}finally{Pop-Location}
