// Uses the installed Rainmeter binary and a disposable, explicitly selected profile.
// This helper never sends a command to a skin from a different process.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

internal static class ReferenceCards {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    struct Startup {
        public int size;
        public string reserved, desktop, title;
        public int x, y, width, height, columns, rows, fill, flags;
        public short show, count;
        public IntPtr data, input, output, error;
    }
    [StructLayout(LayoutKind.Sequential)] struct ProcessInfo {
        public IntPtr process, thread;
        public int pid, tid;
    }
    [StructLayout(LayoutKind.Sequential)] struct Bounds { public int l,t,r,b; }
    [StructLayout(LayoutKind.Sequential)] struct CopyData { public IntPtr id; public int count; public IntPtr text; }
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern IntPtr CreateDesktop(string name,IntPtr device,IntPtr mode,int flags,uint access,IntPtr security);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll",SetLastError=true)] static extern bool SetThreadDesktop(IntPtr desktop);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern bool CreateProcess(string app,StringBuilder line,IntPtr process,IntPtr thread,bool inherit,int flags,IntPtr env,string dir,ref Startup info,out ProcessInfo child);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string name,string title);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Bounds rect);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern IntPtr GetWindowDpiAwarenessContext(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr h,out int pid);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int w,int height,int flags);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h,IntPtr dest,int flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr h,int msg,IntPtr wp,ref CopyData bytes,int flags,int timeout,out IntPtr result);

    static Process Start(string binary,string root,string desktop) {
        var info = new Startup {size=Marshal.SizeOf(typeof(Startup)),desktop=desktop,flags=1,show=0};
        var line = new StringBuilder("\""+binary+"\" \""+Path.Combine(root,"Rainmeter.ini")+"\"");
        ProcessInfo child;
        if(!CreateProcess(binary,line,IntPtr.Zero,IntPtr.Zero,false,0,IntPtr.Zero,root,ref info,out child))
            throw new Exception("Rainmeter creation error "+Marshal.GetLastWin32Error());
        CloseHandle(child.thread);
        try { return Process.GetProcessById(child.pid); }
        finally { CloseHandle(child.process); }
    }

    static void Check(IntPtr h,int pid) {
        int owner;
        if(h==IntPtr.Zero || GetWindowThreadProcessId(h,out owner)==0 || owner!=pid)
            throw new Exception("Isolated Rainmeter skin identity check failed");
    }

    static void Bang(IntPtr h,int pid,string text) {
        Check(h,pid);
        var packet=new CopyData {id=new IntPtr(1),count=2*(text.Length+1),text=Marshal.StringToHGlobalUni(text)};
        try {
            IntPtr result;
            if(SendMessageTimeout(h,0x4a,IntPtr.Zero,ref packet,2,900,out result)==IntPtr.Zero)
                throw new Exception("Fixture command timed out");
        } finally { Marshal.FreeHGlobal(packet.text); }
    }

    static void Capture(IntPtr h,int pid,string file) {
        Check(h,pid);
        // PrintWindow returns the original skin surface before DWM scaling.
        var previous=SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(h));
        try { ReadSkin(h,file); } finally { SetThreadDpiAwarenessContext(previous); }
    }
    static void ReadSkin(IntPtr h,string file) {
        Bounds rect;
        if(!GetWindowRect(h,out rect) || rect.r <= rect.l || rect.b <= rect.t)
            throw new Exception("Empty Rainmeter skin");
        int w=rect.r-rect.l, height=rect.b-rect.t;
        using(var image = new Bitmap(w,height,PixelFormat.Format32bppArgb)) {
            using(var gfx=Graphics.FromImage(image)) {
                var dc=gfx.GetHdc();
                try {
                    if(!PrintWindow(h,dc,2)) throw new Exception("PrintWindow failed");
                } finally { gfx.ReleaseHdc(dc); }
            }
            int colors=0;
            for(int y=1;y<height;y+=3) for(int x=1;x<w;x+=3){
                var color=image.GetPixel(x,y);
                if(color.A>0 && color.R+color.G+color.B>170) colors++;
            }
            Console.WriteLine(Path.GetFileName(file)+" "+w+"x"+height+" visible samples "+colors);
            image.Save(file,ImageFormat.Png);
        }
    }

    static void Run(string program,string root,string output,string desktop) {
        using(var process=Start(program,root,desktop)) {
            var handles = new Dictionary<string, IntPtr>();
            try {
                var limit=DateTime.UtcNow.AddSeconds(13);
                foreach(string skin in File.ReadAllLines(Path.Combine(root,"skins.txt"))) {
                    var path=Path.Combine(root,"Skins","PrismGlass",skin,"Main.ini");
                    IntPtr h;
                    while((h=FindWindow("RainmeterMeterWindow",path))==IntPtr.Zero && DateTime.UtcNow<limit && !process.HasExited)
                        Thread.Sleep(30);
                    Check(h,process.Id);
                    handles.Add(skin,h);
                }
                foreach(var theme in new[] {"Sky","Astro"}) {
                    string marker=Path.Combine(root,"LiquidDesktop","heartbeat.txt");
                    File.WriteAllText(marker,DateTimeOffset.UtcNow.ToUnixTimeSeconds()+" "+theme);
                    foreach(var pair in handles) {
                        string config=" \"PrismGlass\\"+pair.Key+"\"";
                        Bang(pair.Value,process.Id,"[!Show"+config+"][!UpdateMeasure LiquidState"+config+"][!Update"+config+"][!Redraw"+config+"]");
                    }
                    Thread.Sleep(450);
                    foreach(var pair in handles) {
                        SetWindowPos(pair.Value,new IntPtr(-1),300,180,0,0,0x51);
                        Thread.Sleep(20);
                        Capture(pair.Value,process.Id,Path.Combine(output,pair.Key+"-"+theme+".png"));
                    }
                }
            } finally {
                if(!process.HasExited && handles.Count>0) {
                    foreach(var h in handles.Values) {
                        try { Bang(h,process.Id,"!Quit"); } catch(Exception) {}
                        break;
                    }
                }
                if(!process.WaitForExit(2500)) {
                    process.Kill();
                    process.WaitForExit(2500);
                }
            }
        }
    }

    // Rainmeter exposes the original 96-DPI skin in PrintWindow. Compare just
    // its visible content, sampling the Rust frame at corresponding centers.
    // The two compositors own their own glass, so do not score transparency.
    static void Compare(string output,string[] skins) {
        string parent=Directory.GetParent(output).FullName;
        string cards=Path.Combine(parent,"cards");
        string dpiFile=Path.Combine(cards,"dpi.txt");
        if(!File.Exists(dpiFile)) return;
        int dpi=Int32.Parse(File.ReadAllText(dpiFile));
        var lines=new List<string>();
        lines.Add("card,theme,source_width,source_height,rust_dpi,rust_width,rust_height,width_delta_px,height_delta_px,visible_samples,mean_abs_rgb_delta");
        foreach(var skin in skins) foreach(var theme in new[] {"Sky","Astro"}) {
            string file=skin+"-"+theme+".png";
            using(var a=new Bitmap(Path.Combine(output,file)))
            using(var b=new Bitmap(Path.Combine(cards,file))) {
                long diff=0;
                int count=0;
                for(int y=0;y<a.Height;y++) for(int x=0;x<a.Width;x++) {
                    var reference=a.GetPixel(x,y);
                    // PrintWindow may encode uncovered skin pixels as opaque black.
                    if(reference.A<192 || reference.R+reference.G+reference.B<=170) continue;
                    var actual=b.GetPixel((2*x+1)*b.Width/(2*a.Width),(2*y+1)*b.Height/(2*a.Height));
                    diff+=Math.Abs(reference.R-actual.R)+Math.Abs(reference.G-actual.G)+Math.Abs(reference.B-actual.B);
                    count++;
                }
                lines.Add(String.Join(",",skin,theme,a.Width,a.Height,dpi,b.Width,b.Height,
                    b.Width-(a.Width*dpi+48)/96,b.Height-(a.Height*dpi+48)/96,count,
                    count==0?"":(diff/(3.0*count)).ToString("F2",System.Globalization.CultureInfo.InvariantCulture)));
            }
        }
        File.WriteAllLines(Path.Combine(parent,"card-comparison.csv"),lines);
    }

    static int Main(string[] args) {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        string name="PrismReference-"+Guid.NewGuid().ToString("N");
        var desk=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x1ff,IntPtr.Zero);
        if(desk==IntPtr.Zero) throw new Exception("Cannot create reference desktop");
        Exception error=null;
        var thread=new Thread(delegate(){
            try {
                if(!SetThreadDesktop(desk)) throw new Exception("Cannot bind reference desktop");
                Run(args[0],args[1],args[2],name);
                Compare(args[2],File.ReadAllLines(Path.Combine(args[1],"skins.txt")));
            } catch(Exception ex) { error=ex; }
        });
        thread.Start();
        thread.Join();
        CloseDesktop(desk);
        if(error!=null) { Console.Error.WriteLine(error); return 1; }
        return 0;
    }
}
