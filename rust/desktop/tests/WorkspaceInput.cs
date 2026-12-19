using System;
using System.Runtime.InteropServices;
using System.Threading;

// Tests run from a per-monitor-DPI-aware thread. Only injected input starting
// inside this fixture's workspace and ending on it or its Dock is permitted.
public sealed class WorkspaceInput : IDisposable {
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X,Y; }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int L,T,R,B; }
    [StructLayout(LayoutKind.Sequential)] struct Last { public uint Size,Time; }
    [StructLayout(LayoutKind.Explicit,Size=40)] struct Input {
        [FieldOffset(0)]public uint Type;
        [FieldOffset(20)]public uint MouseFlags;
        [FieldOffset(8)]public ushort Key;
        [FieldOffset(12)]public uint KeyFlags;
    }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd,ref Point p);
    [DllImport("user32.dll")] static extern bool GetPhysicalCursorPos(out Point p);
    [DllImport("user32.dll")] static extern bool SetPhysicalCursorPos(int x,int y);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref Last info);
    [DllImport("kernel32.dll")] static extern uint GetTickCount();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w,out uint id);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("gdi32.dll")] static extern IntPtr CreateRectRgn(int l,int t,int r,int b);
    [DllImport("gdi32.dll")] static extern bool PtInRegion(IntPtr r,int x,int y);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr o);
    [DllImport("user32.dll")] static extern int GetWindowRgn(IntPtr w,IntPtr r);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)] static extern int GetClassNameW(IntPtr w,System.Text.StringBuilder name,int capacity);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr w,uint flags);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr w);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr w,IntPtr after,int x,int y,int cx,int cy,uint flags);
    [DllImport("dwmapi.dll")] static extern int DwmFlush();
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr w,int cmd);
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr w);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr w);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr w);
    [DllImport("user32.dll")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32.dll")] static extern uint SendInput(uint count,Input[] inputs,int size);

    readonly IntPtr window,dock;
    readonly uint pid;
    readonly Point origin;
    Point last;
    uint stamp;
    bool held,moved;

    readonly bool layoutOnly;
    public WorkspaceInput(IntPtr window,IntPtr dock,uint pid,bool layoutOnly=false) {
        this.window=window;
        this.dock=dock;
        this.pid=pid;
        this.layoutOnly=layoutOnly;
        Validate();
        if(layoutOnly)return;
        if(IntPtr.Size!=8 || !GetPhysicalCursorPos(out origin)) throw new InvalidOperationException("Expected an x64 interactive desktop.");
        last=origin;
        stamp=LastInput();
    }
    void Validate() {
        foreach(var w in new[]{window,dock})
            if(w==IntPtr.Zero || GetWindowThreadProcessId(w,out var id)==0 || id!=pid)
                throw new InvalidOperationException("Fixture window is missing.");
    }
    static uint LastInput() {
        var info=new Last{Size=8};
        if(!GetLastInputInfo(ref info))throw new InvalidOperationException("No input timestamp.");
        return info.Time;
    }
    public static void RequireIdle() {
        var previous=LastInput();
        uint age=unchecked(GetTickCount()-previous);
        if(age<3000) Thread.Sleep(3000-(int)age);
        if(LastInput()!=previous) throw new InvalidOperationException("Desktop in use. Retry when idle.");
        CheckKeys(false);
    }
    static void CheckKeys(bool leftHeld) {
        foreach(int key in new[]{1,2,4,5,6,16,17,18,27,91,92})
            if((GetAsyncKeyState(key)&0x8000)!=0 && !(key==1 && leftHeld))
                throw new InvalidOperationException("Input already in use.");
    }
    public void Guard() {
        if(layoutOnly)throw new InvalidOperationException("Physical input disabled.");
        Validate();
        if(LastInput()!=stamp)
            throw new InvalidOperationException("New input arrived outside the fixture. Retry on an idle desktop.");
        if(!GetPhysicalCursorPos(out var p) || p.X!=last.X || p.Y!=last.Y)
            throw new InvalidOperationException("Pointer moved outside the fixture. Retry on an idle desktop.");
        CheckKeys(held);
    }
    void Settle(int delay) {
        // Only absorb the immediate LASTINPUTINFO update from our own event.
        Thread.Sleep(Math.Min(delay,24));
        if(!GetPhysicalCursorPos(out var p) || p.X!=last.X || p.Y!=last.Y)
            throw new InvalidOperationException("Pointer left the fixture.");
        stamp=LastInput();
        if(delay>24) Thread.Sleep(delay-24);
        Guard();
    }
    public static void BackWithMatte(IntPtr candidate,IntPtr matte,uint expectedPid) {
        // Leave all product surfaces in their natural Z order. In particular
        // a capture must not lift a maximized window above its own top bar.
        if(GetWindowThreadProcessId(candidate,out var id)==0 || id!=expectedPid ||
           !IsWindowVisible(candidate) || IsIconic(candidate) ||
           GetWindowThreadProcessId(matte,out var owner)==0 || owner!=Environment.ProcessId)
            throw new InvalidOperationException("Invalid capture pair.");
        const uint placeBehind=0x200|0x40|0x10|0x02|0x01; // NOOWNERZORDER, SHOW, NOACTIVATE, NOMOVE, NOSIZE
        if(!SetWindowPos(matte,candidate,0,0,0,0,placeBehind) || DwmFlush()<0)
            throw new InvalidOperationException("Cannot back the candidate safely.");
    }
    public static int[] Outline(IntPtr w) {
        if(!GetWindowRect(w,out var b) || !IsWindowVisible(w) || IsIconic(w))
            throw new InvalidOperationException("Missing workspace bounds.");
        var region=CreateRectRgn(0,0,0,0);
        if(region==IntPtr.Zero) throw new InvalidOperationException("Cannot allocate test region.");
        try {
            int kind=GetWindowRgn(w,region);
            if(IsZoomed(w)) {
                if(kind!=0) throw new InvalidOperationException("Maximized workspace is still clipped.");
                return Array.Empty<int>();
            }
            if(kind!=3) throw new InvalidOperationException("Normal workspace has no round window region.");
            int radius=(int)((GetDpiForWindow(w)*20+48)/96);
            var profile=new int[radius+1];
            for(int y=0;y<=radius;y++){
                int d=0;
                while(d<=radius && !PtInRegion(region,d,y)) d++;
                double dy=Math.Max(0,radius-y-0.5), limit=Math.Pow(radius,4)-Math.Pow(dy,4);
                bool Inside(int x) => Math.Pow(Math.Max(0,radius-x-0.5),4)<=limit;
                if(d>radius || !Inside(d) || (d>0 && Inside(d-1)))
                    throw new InvalidOperationException("Workspace clip departed from the continuous 20 DIP corner.");
                profile[y]=d;
            }
            foreach(bool right in new[]{false,true})foreach(bool bottom in new[]{false,true}){
                for(int y=0;y<=radius;y++) {
                    int d=profile[y];
                    int x1=right ? b.R-b.L-1-d : d, y1=bottom ? b.B-b.T-1-y : y;
                    if(!PtInRegion(region,x1,y1) || PtInRegion(region,x1+(right?1:-1),y1))
                        throw new InvalidOperationException("Asymmetric physical window corners.");
                }
                foreach(int offset in new[]{0,(radius*2+2)/5}){
                    var p=new Point{X=right?b.R-1-offset:b.L+offset,Y=bottom?b.B-1-offset:b.T+offset};
                    bool hit=GetAncestor(WindowFromPoint(p),2)==w;
                    if(hit!=(offset>0)) throw new InvalidOperationException("Corner hit ownership mismatch.");
                }
            }
            return profile;
        }finally{DeleteObject(region);}
    }
    public int[] State() {
        Validate();
        var p=new Point();
        if(!GetWindowRect(window,out var r) || !GetClientRect(window,out var c) || !ClientToScreen(window,ref p)
           || !GetWindowRect(dock,out var d))throw new InvalidOperationException("Missing test coordinates.");
        return new[]{r.L,r.T,r.R-r.L,r.B-r.T, p.X,p.Y,c.R,c.B, (int)GetDpiForWindow(window),
            IsWindowVisible(window)?1:0,GetForegroundWindow()==window?1:0,IsIconic(window)?1:0,
            IsZoomed(window)?1:0,d.L,d.T,d.R-d.L,d.B-d.T};
    }
    public void Focus() {
        Guard();
        if(!IsWindowVisible(window)) throw new InvalidOperationException("The workbench is hidden.");
        if(IsIconic(window)) ShowWindow(window,9);
        SetForegroundWindow(window);
    }
    public void ActivateAt(int x,int y) {
        // Windows can decline programmatic focus from a background runner.
        // Use the inert product wordmark only, never click through a cover.
        Guard();
        if(GetForegroundWindow()==window)return;
        if(IsIconic(window) || !SetWindowPos(window,IntPtr.Zero,0,0,0,0,0x213) || DwmFlush()<0)
            throw new InvalidOperationException("Cannot place fixture.");
        Hover(x,y);
        Guard();
        if(GetForegroundWindow()==window)return;
        Owns(last,window);
        var clicks=new[]{new Input{MouseFlags=2},new Input{MouseFlags=4}};
        var sent=SendInput(2,clicks,40);
        held=sent==1;
        if(sent!=2)throw new InvalidOperationException("Fixture activation failed.");
        Settle(85);
    }
    public void Fit(int l,int t,int w,int h) {
        if(layoutOnly) Validate(); else Guard();
        if(!SetWindowPos(window,IntPtr.Zero,l,t,w,h,0x200))throw new InvalidOperationException("Cannot resize fixture.");
    }
    public void Zoom(bool maximize) {
        Validate();
        ShowWindow(window,maximize ? 3 : 9);
    }
    void Owns(Point p,IntPtr expected,bool settling=false) {
        // On maximize an auto-hidden product bar can cover the lamps until
        // its next frame. Wait only for our process, never click through it.
        for(int i=0;;i++) {
            var root=GetAncestor(WindowFromPoint(p),2);
            if(root==expected && IsWindowVisible(expected))return;
            GetWindowThreadProcessId(root,out var owner);
            if(!settling || i>=32 || owner!=pid) {
                var name=new System.Text.StringBuilder(128);GetClassNameW(root,name,name.Capacity);
                throw new InvalidOperationException("Fixture hit is obstructed at "+p.X+","+p.Y+" by "+name+
                    " (fixture="+(owner==pid)+", foreground="+(GetForegroundWindow()==window)+").");
            }
            Thread.Sleep(24);
            Guard();
        }
    }
    public void Hover(int x,int y) {
        var dest=new Point{X=x,Y=y};
        Guard();
        Owns(dest,window,true);
        Move(dest);
        Owns(dest,window);
    }
    void Move(Point dest) {
        Guard();
        if(!SetPhysicalCursorPos(dest.X,dest.Y)) throw new InvalidOperationException("Pointer motion failed.");
        last=dest;moved=true;
        Settle(18);
    }
    public void Down() {
        Guard();
        if(held||GetForegroundWindow()!=window)throw new InvalidOperationException("Workbench lost focus.");
        Owns(last,window);
        if(SendInput(1,new[]{new Input{MouseFlags=2}},40)!=1)throw new InvalidOperationException("Mouse down failed.");
        held=true;
        Settle(65);
    }
    public void Up() {
        if(!held)return;
        Guard();
        if(SendInput(1,new[]{new Input{MouseFlags=4}},40)!=1)throw new InvalidOperationException("Mouse up failed.");
        held=false;
        Settle(55);
    }
    public void Drag(int x,int y,bool toDock,bool cancel,int delay) {
        if(!held) throw new InvalidOperationException("Missing drag source.");
        var start=last;
        var end=new Point{X=x,Y=y};
        if(toDock)Owns(end,dock);
        int count=Math.Clamp((Math.Abs(x-start.X)+Math.Abs(y-start.Y))/15,8,40);
        for(int i=1;i<=count;i++){
            if(GetForegroundWindow()!=window) throw new InvalidOperationException("Foreground changed during drag.");
            Move(new Point{X=start.X+(x-start.X)*i/count,Y=start.Y+(y-start.Y)*i/count});
            if(i==3)Thread.Sleep(100);
        }
        if(delay>0)Thread.Sleep(Math.Min(2000,delay));
        Guard();
        if(cancel) Escape();
        else if(toDock) Owns(last,dock);
        else Owns(last,window);
    }
    void Escape(){
        if(!held||GetForegroundWindow()!=window)return;
        var inputs=new[]{new Input{Type=1,Key=27},new Input{Type=1,Key=27,KeyFlags=2}};
        if(SendInput(2,inputs,40)!=2)throw new InvalidOperationException("Escape failed.");
        Settle(90);
    }
    public void Dispose() {
        if(held){
            try{Guard();Escape();}
            catch(InvalidOperationException){moved=false;}
            finally{if(held){SendInput(1,new[]{new Input{MouseFlags=4}},40);held=false;}}
        }
        if(!moved)return;
        // Account for the restoration event before handing off to a new guard.
        try{Move(origin);}catch(InvalidOperationException){}
        moved=false;
    }
}
