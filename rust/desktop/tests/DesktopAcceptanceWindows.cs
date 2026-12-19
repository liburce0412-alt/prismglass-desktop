using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class DesktopAcceptanceWindows {
    delegate bool Visit(IntPtr w, IntPtr data);
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X,Y; }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left,Top,Right,Bottom; }
    [DllImport("user32.dll")] static extern bool EnumWindows(Visit v,IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr w,Visit v,IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w,out Rect r);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point pt);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr w,StringBuilder s,int max);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr w,StringBuilder s,int max);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w,out uint pid);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr w,int id);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,EntryPoint="SendMessageTimeoutW")] static extern IntPtr TextMessage(IntPtr w,uint msg,IntPtr wp,string text,uint flags,uint timeout,out IntPtr result);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,EntryPoint="SendMessageTimeoutW")] static extern IntPtr ReadText(IntPtr w,uint msg,IntPtr wp,StringBuilder text,uint flags,uint timeout,out IntPtr result);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,EntryPoint="SendMessageTimeoutW")] static extern IntPtr Msg(IntPtr w,uint msg,IntPtr wp,IntPtr lp,uint flags,uint timeout,out IntPtr result);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr w,uint msg,IntPtr wp,IntPtr lp);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr w,IntPtr after,int x,int y,int width,int height,uint flags);
    static string Class(IntPtr w) { var s=new StringBuilder(128);GetClassNameW(w,s,s.Capacity);return s.ToString(); }
    static string Name(IntPtr w) { var s=new StringBuilder(256);GetWindowTextW(w,s,s.Capacity);return s.ToString(); }
    public static IntPtr[] Owned(uint pid,string className,string captionPrefix) {
        var result=new List<IntPtr>();
        EnumWindows((w,_)=>{
            GetWindowThreadProcessId(w,out var actual);
            if(actual==pid && IsWindowVisible(w) && Class(w)==className && Name(w).StartsWith(captionPrefix,StringComparison.Ordinal)) result.Add(w);
            return true;
        },IntPtr.Zero);
        return result.ToArray();
    }
    public static IntPtr InitialMask(string binary) {
        IntPtr result=IntPtr.Zero;
        EnumWindows((w,_)=>{
            if(!IsWindowVisible(w)) return true;
            string type=Class(w);
            if(type!="PrismGlassRustStaticMask" && !(type=="PrismGlassRustDesktopLayer" && Name(w).StartsWith("PrismGlass 正在开启桌面",StringComparison.Ordinal))) return true;
            GetWindowThreadProcessId(w,out var pid);
            try { using(var p=Process.GetProcessById((int)pid)) {
                if(!string.Equals(p.MainModule.FileName,binary,StringComparison.OrdinalIgnoreCase)) return true;
            } } catch(System.ComponentModel.Win32Exception){return true;} catch(ArgumentException){return true;}
            if(GetWindowRect(w,out var r) && WindowFromPoint(new Point{X=(r.Left+r.Right)/2,Y=(r.Top+r.Bottom)/2})==w) {result=w;return false;}
            return true;
        },IntPtr.Zero); return result;
    }
    public static bool ClickAppCenter(IntPtr dock) {
        if(!GetWindowRect(dock,out var r)) return false;
        int width=r.Right-r.Left,height=r.Bottom-r.Top,x=(int)(width*.055),y=(int)(height*.68);
        if(height>width){x=width/2;y=(int)(height*.08);}
        if(WindowFromPoint(new Point{X=r.Left+x,Y=r.Top+y})!=dock) return false;
        var xy=(IntPtr)((x & 65535) | (y<<16));
        return PostMessageW(dock,0x201,(IntPtr)1,xy) && PostMessageW(dock,0x202,IntPtr.Zero,xy);
    }
    public static int[] VisibleControlIds(IntPtr parent,int[] ids) {
        var result=new List<int>();
        foreach(int id in ids) { var w=GetDlgItem(parent,id); if(w!=IntPtr.Zero && IsWindowVisible(w)) result.Add(id); }
        return result.ToArray();
    }
    // Reject older packages before startup. Also require the per-profile runtime
    // acknowledgement, since the regular desktop may enumerate running apps.
    public static void RequireToolSample(string binary) {
        var bytes = File.ReadAllBytes(binary).AsSpan();
        if (bytes.IndexOf(Encoding.UTF8.GetBytes("sidebar-qa-no-app-scan.txt")) < 0)
            throw new InvalidOperationException("This build lacks the private sample guard.");
        // WeatherClient.search(query, false) can go online if no local city matches.
        if (bytes.IndexOf(Encoding.UTF8.GetBytes("南昌市\t江西\tNanchang\t")) < 0)
            throw new InvalidOperationException("This build lacks the bundled Nanchang entry for local lookup.");
    }
    public static string OwnedControlText(IntPtr parent, int id, uint pid) {
        if (pid == 0 || GetWindowThreadProcessId(parent, out var owner) == 0 || owner != pid)
            throw new InvalidOperationException("The test window is no longer owned by the isolated host.");
        var field = GetDlgItem(parent, id);
        if (field == IntPtr.Zero) return "";
        if (GetWindowThreadProcessId(field, out var child) == 0 || child != pid)
            throw new InvalidOperationException("The native field belongs to a different process.");
        return FieldText(field);
    }
    public static IntPtr FirstChild(IntPtr parent,string cls) {
        IntPtr result=IntPtr.Zero;
        EnumChildWindows(parent,(w,_)=> { if(IsWindowVisible(w)&&Class(w)==cls) {result=w;return false;}return true; },IntPtr.Zero);return result;
    }
    public static void SetText(IntPtr w,string text) {
        if(w==IntPtr.Zero || TextMessage(w,12,IntPtr.Zero,text,2,1000,out var ack)==IntPtr.Zero || ack==IntPtr.Zero) throw new InvalidOperationException("The native text field did not accept input.");
    }
    public static string StaticLabels(IntPtr parent) {
        var labels=new List<string>();
        EnumChildWindows(parent,(w,_)=>{
            if(!IsWindowVisible(w) || Class(w)!="Static") return true;
            var s=new StringBuilder(2048);
            if(ReadText(w,13,(IntPtr)s.Capacity,s,2,350,out var result)!=IntPtr.Zero && result!=IntPtr.Zero) labels.Add(s.ToString());
            return true;
        },IntPtr.Zero); return string.Join(" | ",labels);
    }
    public static bool ListSelected(IntPtr w) => w!=IntPtr.Zero && Msg(w,0x188,IntPtr.Zero,IntPtr.Zero,2,300,out var r)!=IntPtr.Zero && r.ToInt64()>=0;
    public static bool AcceptFile(IntPtr dialog,string filename) {
        if(!File.Exists(filename)) return false;
        var edit=FirstChild(dialog,"Edit");
        if(edit==IntPtr.Zero) return false;
        SetText(edit,filename);
        return PostMessageW(dialog,0x111,(IntPtr)1,GetDlgItem(dialog,1));
    }
    public static bool TestNarrowSettings(IntPtr window) {
        var combo=GetDlgItem(window,203);
        if(combo==IntPtr.Zero || !GetWindowRect(window,out var r) ||
            Msg(combo,0x14e,(IntPtr)3,IntPtr.Zero,2,500,out var index)==IntPtr.Zero || index.ToInt32()!=3) return false;
        if(!PostMessageW(window,0x111,(IntPtr)((1<<16)|203),combo)) return false;
        int width=Math.Min(1050,r.Right-r.Left),height=Math.Min(810,r.Bottom-r.Top);
        return SetWindowPos(window,IntPtr.Zero,(r.Left+r.Right-width)/2,(r.Top+r.Bottom-height)/2,width,height,0x14);
    }
    public static void DefaultTextSize(IntPtr window) {
        var combo=GetDlgItem(window,203);
        if(Msg(combo,0x14e,(IntPtr)1,IntPtr.Zero,2,500,out var index)==IntPtr.Zero || index.ToInt32()!=1
            || !PostMessageW(window,0x111,(IntPtr)((1<<16)|203),combo)) throw new InvalidOperationException("Unable to restore test text size.");
    }
    public static string FieldText(IntPtr control) {
        var s=new StringBuilder(2048);
        return ReadText(control,13,(IntPtr)s.Capacity,s,2,500,out var result)!=IntPtr.Zero ? s.ToString() : "";
    }
    public static string ShellVisibility() {
        var rows=new List<string>();
        EnumWindows((w,_)=>{
            string cls=Class(w);
            if(cls=="Shell_TrayWnd" || cls=="Shell_SecondaryTrayWnd") rows.Add(cls+":"+w.ToInt64()+":"+IsWindowVisible(w));
            if(cls=="Progman" || cls=="WorkerW") EnumChildWindows(w,(child,d)=>{
                if(Class(child)=="SysListView32" && Name(child)=="FolderView") rows.Add("FolderView:"+child.ToInt64()+":"+IsWindowVisible(child));return true;
            },IntPtr.Zero);
            return true;
        },IntPtr.Zero);
        rows.Sort();return string.Join(",",rows);
    }
}
