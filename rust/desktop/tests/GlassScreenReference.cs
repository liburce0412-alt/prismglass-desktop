using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

// The reference image comes only from Lively's monitor-sized mpv child.
// The desktop capture is restricted to a tested layer above our own opaque window.
public static class GlassScreenReference
{
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect {
        public int Left, Top, Right, Bottom;
        public int Width => Right - Left;
        public int Height => Bottom - Top;
        public Rect(int x, int y, int w, int h) { Left=x; Top=y; Right=x+w; Bottom=y+h; }
        public bool Contains(Rect other) => Left <= other.Left && Top <= other.Top && Right >= other.Right && Bottom >= other.Bottom;
        public bool Intersects(Rect other) => Left < other.Right && Right > other.Left && Top < other.Bottom && Bottom > other.Top;
    }
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
    struct DisplayDevice {
        public uint Size;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)] public string Name;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string Description;
        public uint State;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string Id;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string Key;
    }
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool EnumDisplayDevicesW(string name,uint index,ref DisplayDevice display,uint flags);
    delegate bool Visit(IntPtr window, IntPtr arg);
    [DllImport("user32.dll")] static extern bool EnumWindows(Visit visit, IntPtr arg);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr w, Visit visit, IntPtr arg);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr w, StringBuilder name, int max);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowW(string cls, string title);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w, out uint pid);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Rect r);
    [DllImport("user32.dll")] static extern int GetWindowRgnBox(IntPtr w, out Rect r);
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X,Y; }
    [DllImport("user32.dll")] static extern bool GetPhysicalCursorPos(out Point point);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern IntPtr WindowStyle(IntPtr w,int index);
    [DllImport("user32.dll")] static extern bool GetLayeredWindowAttributes(IntPtr w,out uint key,out byte alpha,out uint flags);
    [DllImport("user32.dll")] static extern bool GetWindowDisplayAffinity(IntPtr w, out uint affinity);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr w);
    [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr w);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr w, uint cmd);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr dpi);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint ex, string cls, string title, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr inst, IntPtr param);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessageW(IntPtr w, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr w);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr w);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr w, IntPtr dc);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern bool UpdateWindow(IntPtr w);
    [DllImport("user32.dll")] static extern bool RedrawWindow(IntPtr w,IntPtr rect,IntPtr region,uint flags);
    [DllImport("dwmapi.dll")] public static extern int DwmFlush();
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr w, uint attr, out uint value, uint size);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr dst, int x, int y, int w, int h, IntPtr src, int sx, int sy, uint op);

    public sealed class ProductLog {
        readonly List<string> lines=new List<string>();
        readonly List<long> ticks=new List<long>();
        public ProductLog(Process process) {
            process.OutputDataReceived+=(s,e) => {
                if(e.Data!=null) lock(lines) { lines.Add(e.Data); ticks.Add(Stopwatch.GetTimestamp()); }
            };
            process.BeginOutputReadLine();
        }
        public int Count(string value) { lock(lines) return lines.FindAll(line=>line==value).Count; }
        public long AgeMs(string value) { lock(lines) return (Stopwatch.GetTimestamp()-ticks[lines.LastIndexOf(value)])*1000/Stopwatch.Frequency; }
        public override string ToString() { lock(lines) return string.Join(Environment.NewLine,lines); }
    }

    public static IntPtr Owner(string profile) {
        ulong key=0xcbf29ce484222325UL;
        foreach (byte ch in Encoding.UTF8.GetBytes(Path.GetFullPath(profile).Replace('/', '\\').ToLowerInvariant()))
            key=unchecked((key^ch)*0x100000001b3UL);
        return FindWindowW("PrismGlassRustDesktopHost-"+key.ToString("x16"), "PrismGlass 桌面");
    }
    public static string DisplayPath(string name) {
        var device=new DisplayDevice { Size=(uint)Marshal.SizeOf<DisplayDevice>() };
        return EnumDisplayDevicesW(name,0,ref device,1) && !string.IsNullOrWhiteSpace(device.Id) ? device.Id : name;
    }
    static string Class(IntPtr w) {
        var text=new StringBuilder(96); GetClassNameW(w, text, text.Capacity); return text.ToString();
    }
    public static Rect Bounds(IntPtr w) {
        if (!GetWindowRect(w,out var r) || r.Width<=0 || r.Height<=0) throw new InvalidOperationException("Window bounds unavailable.");
        return r;
    }
    public static Rect Surface(IntPtr w, string kind, Rect screen, uint dpi) {
        var r=Bounds(w);
        int region=GetWindowRgnBox(w,out var clip);
        if (region>=2) r=new Rect(r.Left+clip.Left,r.Top+clip.Top,clip.Width,clip.Height);
        if(kind=="dock") {
            int top=(int)Math.Round(r.Height*(28.0/104));
            r=new Rect(r.Left,r.Top+top,r.Width,r.Height-top);
        } else if(kind=="top") {
            r=new Rect(r.Left,r.Top,r.Width,Math.Min(r.Height,(int)Math.Round(40*dpi/96.0)));
        } else {
            double scale=Math.Clamp(Math.Min((screen.Height-240)/680.0,(screen.Width-48)/852.0),0.5,1.25);
            int width=Math.Min(r.Width,(int)Math.Round(88*scale));
            r=new Rect(kind=="left" ? r.Left : r.Right-width,r.Top,width,r.Height);
        }
        if (!screen.Contains(r) || r.Width<25 || r.Height<15) throw new InvalidOperationException("Unexpected physical glass bounds: "+kind);
        return r;
    }
    public static IntPtr WallpaperPlayer(Rect screen) {
        var players=new HashSet<IntPtr>();
        EnumWindows((shell,_) => {
            string cls=Class(shell);
            if(cls!="WorkerW" && cls!="Progman") return true;
            GetWindowThreadProcessId(shell,out var pid);
            using(var p=Process.GetProcessById((int)pid)) if(!string.Equals(p.ProcessName,"explorer",StringComparison.OrdinalIgnoreCase)) return true;
            EnumChildWindows(shell,(child,data) => {
                if(!IsWindowVisible(child) || IsIconic(child) || !GetWindowRect(child,out var r) ||
                   !screen.Contains(r) || !r.Contains(screen) || (GetWindowDisplayAffinity(child,out var a) && a!=0)) return true;
                GetWindowThreadProcessId(child,out var childPid);
                try {
                    using(var p=Process.GetProcessById((int)childPid)) {
                        string image=p.MainModule.FileName;
                        if(image.EndsWith(@"\plugins\mpv\mpv.exe",StringComparison.OrdinalIgnoreCase) &&
                           File.Exists(Path.Combine(Path.GetDirectoryName(Path.GetDirectoryName(Path.GetDirectoryName(image))), "Lively.exe")))
                            players.Add(child);
                    }
                } catch (System.ComponentModel.Win32Exception) {}
                return true;
            },IntPtr.Zero);
            return true;
        },IntPtr.Zero);
        if(players.Count!=1) throw new InvalidOperationException("Expected exactly one matching Lively mpv child on the target screen; found "+players.Count);
        foreach(var p in players) return p;
        throw new InvalidOperationException();
    }
    public static IntPtr WallpaperBitmap(IntPtr player, Rect screen) {
        if(WallpaperPlayer(screen)!=player) throw new InvalidOperationException("The wallpaper player identity changed.");
        return Copy(player,screen,true);
    }
    public static IntPtr OwnedWindowBitmap(IntPtr window, uint expectedPid) {
        GetWindowThreadProcessId(window,out var pid);
        if(pid!=expectedPid || !IsWindowVisible(window) || (GetWindowDisplayAffinity(window,out var a) && a!=0))
            throw new InvalidOperationException("The test window does not belong to the visible candidate.");
        return Copy(window,Bounds(window),true);
    }
    static IntPtr Copy(IntPtr window, Rect rect, bool print) {
        IntPtr src=GetDC(IntPtr.Zero), temp=IntPtr.Zero, bitmap=IntPtr.Zero, original=IntPtr.Zero;
        try {
            if(src==IntPtr.Zero || (temp=CreateCompatibleDC(src))==IntPtr.Zero ||
               (bitmap=CreateCompatibleBitmap(src,rect.Width,rect.Height))==IntPtr.Zero ||
               (original=SelectObject(temp,bitmap))==IntPtr.Zero)
                throw new InvalidOperationException("The capture bitmap could not be allocated.");
            if(!(print ? PrintWindow(window,temp,2) : BitBlt(temp,0,0,rect.Width,rect.Height,src,rect.Left,rect.Top,0x40CC0020)))
                throw new InvalidOperationException("The physical capture failed.");
            IntPtr result=bitmap; bitmap=IntPtr.Zero; return result;
        } finally {
            if(original!=IntPtr.Zero) SelectObject(temp,original);
            if(bitmap!=IntPtr.Zero) DeleteObject(bitmap);
            if(temp!=IntPtr.Zero) DeleteDC(temp);
            if(src!=IntPtr.Zero) ReleaseDC(IntPtr.Zero,src);
        }
    }
    public static IntPtr FocusAnchor(Rect screen) {
        // A tiny owned foreground window avoids covering a glass edge or sampling a private application.
        var w=CreateWindowExW(0x80,"STATIC","PrismGlass local glass check",0x90000004,
            screen.Left+screen.Width/2,screen.Top+screen.Height/2,12,12,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
        SetForegroundWindow(w);
        return w;
    }
    public static IntPtr Matte(Rect screen, IntPtr bitmap) {
        var w=CreateWindowExW(0x08000080,"STATIC",null,0x8000000e,
            screen.Left,screen.Top,screen.Width,screen.Height,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
        if(w==IntPtr.Zero) throw new InvalidOperationException("Could not create the reference window.");
        SetMatte(w,bitmap);
        return w;
    }
    public static void SetMatte(IntPtr w, IntPtr bitmap) { SendMessageW(w,0x172,IntPtr.Zero,bitmap); UpdateWindow(w); DwmFlush(); }
    // STATIC was hidden when it received STM_SETIMAGE. A PowerShell host has
    // no WM_PAINT pump. Commit the visible opaque backing before any read.
    public static void CommitMatte(IntPtr w) {
        if(!IsWindowVisible(w) || !RedrawWindow(w,IntPtr.Zero,IntPtr.Zero,0x105) || DwmFlush()<0)
            throw new InvalidOperationException("The reference backing did not present.");
    }
    public static void BackSingle(IntPtr matte, IntPtr window) {
        // Promote only the two test windows, keeping all unrelated owners
        // untouched. Do not take a frame if the validation below sees a gap.
        if(!SetWindowPos(matte,new IntPtr(-1),0,0,0,0,0x253) ||
           !SetWindowPos(window,new IntPtr(-1),0,0,0,0,0x213))
            throw new InvalidOperationException("Cannot place the test pair.");
        CommitMatte(matte);
    }
    public static void Stack(IntPtr matte, IntPtr[] surfaces) {
        // Only our own candidate and normal nonactivating reference window are moved in Z order.
        if(!SetWindowPos(matte,new IntPtr(-1),0,0,0,0,0x53)) throw new InvalidOperationException("Failed to place the reference.");
        foreach(var w in surfaces)
            if(!SetWindowPos(w,new IntPtr(-1),0,0,0,0,0x13)) throw new InvalidOperationException("Failed to place a candidate surface.");
        // WebView2 can asynchronously bring its owner to the front. Keep the
        // neutral backing directly behind the single surface and check the
        // entire intervening Z order again in PhysicalBitmap before copying.
        if(surfaces.Length==1 && !SetWindowPos(matte,surfaces[0],0,0,0,0,0x13))
            throw new InvalidOperationException("Cannot back the candidate with its reference.");
        CommitMatte(matte);
    }
    static bool CursorOverlayAway(IntPtr w,Rect rect) {
        if(Class(w)!="CodexComputerUseCursorOverlay" || (WindowStyle(w,-20).ToInt64()&0x08080020)!=0x08080020
           || !GetLayeredWindowAttributes(w,out var key,out var alpha,out var flags) || key!=0 || alpha!=255 || flags!=3
           || !GetPhysicalCursorPos(out var p) || new Rect(p.X-80,p.Y-80,160,160).Intersects(rect)) return false;
        GetWindowThreadProcessId(w,out var pid);
        try {
            using(var process=Process.GetProcessById((int)pid)) {
                string path=process.MainModule.FileName;
                return path.IndexOf(@"\WindowsApps\OpenAI.Codex_",StringComparison.OrdinalIgnoreCase)>=0
                    && path.EndsWith(@"\@oai\sky\bin\windows\codex-computer-use.exe",StringComparison.OrdinalIgnoreCase);
            }
        } catch (System.ComponentModel.Win32Exception) {return false;} catch(ArgumentException){return false;}
    }
    public static IntPtr PhysicalBitmap(IntPtr matte, IntPtr target, Rect rect) {
        return PhysicalBitmap(matte,target,rect,0);
    }
    public static IntPtr PhysicalBitmap(IntPtr matte, IntPtr target, Rect rect, uint productPid) {
        CheckCaptureStack(matte,target,rect,productPid);
        var bitmap=Copy(IntPtr.Zero,rect,false);
        try {
            CheckCaptureStack(matte,target,rect,productPid);
            return bitmap;
        } catch {
            DeleteObject(bitmap);
            throw;
        }
    }
    static void CheckCaptureStack(IntPtr matte, IntPtr target, Rect rect, uint productPid) {
        bool seenTarget=target==IntPtr.Zero;
        for(var w=GetTopWindow(IntPtr.Zero);w!=IntPtr.Zero;w=GetWindow(w,2)) {
            if(w==matte) {
                if(!seenTarget || !IsWindowVisible(matte) || !Bounds(matte).Contains(rect))
                    throw new InvalidOperationException("Candidate or its opaque reference is obscured.");
                return;
            }
            if(!IsWindowVisible(w) || IsIconic(w) || (DwmGetWindowAttribute(w,14,out var cloak,4)==0 && cloak!=0)) continue;
            if(w==target) {
                if(productPid!=0) {
                    GetWindowThreadProcessId(w,out var targetPid);
                    if(targetPid!=productPid) throw new InvalidOperationException("The capture target changed ownership.");
                }
                seenTarget=true;
                continue;
            }
            if(!GetWindowRect(w,out var other) || !other.Intersects(rect)) continue;
            int state=GetWindowRgnBox(w,out var clip);
            if(state==1 || (state>=2 && !new Rect(other.Left+clip.Left,other.Top+clip.Top,clip.Width,clip.Height).Intersects(rect))) continue;
            if(CursorOverlayAway(w,rect)) continue;
            if(productPid!=0 && Class(w)=="PrismGlassRustDesktopLayer") {
                GetWindowThreadProcessId(w,out var pid);
                if(pid==productPid) continue;
            }
            GetWindowThreadProcessId(w,out var overlayPid);
            throw new InvalidOperationException("A visible "+Class(w)+" window ("+overlayPid+", "+other.Width+"x"+other.Height+", above target "+(!seenTarget)+") overlaps the capture; no pixels saved.");
        }
        throw new InvalidOperationException("Opaque reference not found.");
    }
}
