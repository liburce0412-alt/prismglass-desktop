# Run the pinned release's Split and PrepareLayout with in-memory groups
# for the non-active split and remember-size reopening paths. The fixture
# supplies placement reads, but no Win32 or desktop operations.
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../../..").Path
$release = 'a299711d7e63a6f1386369b953f775635053fead'
$source = (git -C $repo show "${release}:src/LiquidDesktop/StageManager.cs") -join "`n"
if ($LASTEXITCODE -ne 0) { throw "Missing pinned 2.0.1 source $release" }
$start = $source.IndexOf(' internal async void Split(Group source,Member member){', [StringComparison]::Ordinal)
if ($start -lt 0) { throw 'Pinned Split method not found' }
$end = $source.IndexOf(' async void Stop(){', $start, [StringComparison]::Ordinal)
if ($end -lt 0) { throw 'Pinned Split method boundary not found' }
$method = $source.Substring($start, $end - $start)
$planStart = $source.IndexOf(' bool PreserveLayout(Group group,string reason)', [StringComparison]::Ordinal)
$planEnd = $source.IndexOf(' internal async void Warm(Group next)', [StringComparison]::Ordinal)
if ($planStart -lt 0 -or $planEnd -le $planStart) { throw 'Pinned planning methods not found' }
$planning = $source.Substring($planStart, $planEnd - $planStart)
$outgoing = 'foreach(var member in members)member.layout=Read(member.window);'
if ($source.IndexOf($outgoing, [StringComparison]::Ordinal) -lt 0) { throw 'Pinned outgoing placement capture not found' }
$fixture = @'
using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
public sealed class StageSplitReference {
    internal sealed class Window { internal long handle = 1; internal Placement visible; }
    internal sealed class Member {
        internal Window window = new Window();
        internal Placement layout,standalone;
    }
    internal sealed class Group {
        internal string monitor = "fixture", layoutNotice = "prior";
        internal bool restoreStandalone = false, layoutPending = false;
        internal List<Member> members = new List<Member>();
    }
    internal struct RECT {
        public int l,t,r,b;
        public RECT(int l,int t,int r,int b) { this.l=l;this.t=t;this.r=r;this.b=b; }
    }
    internal struct Placement { public int length,show,flags; public RECT normal; }
    struct POINT { public int x,y; }
    struct MinMax { public POINT minTrack,maxTrack; }
    struct Rectangle {
        public int Left,Top,Right,Bottom,Width,Height;
        public int X => Left; public int Y => Top;
        public Rectangle(int v) { Left=Top=Right=Bottom=Width=Height=v; }
        public static Rectangle FromLTRB(int l,int t,int r,int b) { throw new Exception("native origin read"); }
    }
    sealed class Screen {
        public Rectangle WorkingArea=new Rectangle(0),Bounds=new Rectangle(0);
        public string DeviceName => throw new Exception("native display name");
        public static System.Collections.Generic.List<Screen> AllScreens => throw new Exception("native display list");
    }
    sealed class StageStrip { public Rectangle OccupiedBounds => throw new Exception("native strip bounds"); }
    Dictionary<string, Rectangle> areas = new Dictionary<string,Rectangle>();
    Dictionary<string, StageStrip> strips = new Dictionary<string,StageStrip>();
    static class DockBackend {
        public static bool Valid(Window w) { return w != null; }
        public static bool CanManage(Window w) { return w != null; }
    }
    static class NativeWindowMotion { public static bool IsIconic(IntPtr h) { throw new Exception("native visibility read"); } }
    Placement Read(Window w) { return w.visible; }
    Rectangle AvailableArea(Rectangle area,Rectangle[] obstacles) { throw new Exception("native work area"); }
    Rectangle[] LayoutCells(Rectangle area,int count,string layout) { throw new Exception("tiled layout"); }
    Rectangle PlacementBounds(Placement p,Screen screen,bool tool) { throw new Exception("native placement"); }
    static IntPtr GetWindowLongPtr(IntPtr h,int kind) { throw new Exception("native HWND read"); }
    static int GetSystemMetrics(int kind) { throw new Exception("native metrics"); }
    static IntPtr SendMessageTimeout(IntPtr h,int msg,IntPtr a,ref MinMax b,int f,int ms,out IntPtr res) {
        throw new Exception("native message");
    }
    string singleSize="remember",groupLayout="auto";
    int maxWidth=85,maxHeight=85,epoch=1,pendingStates=0;
    bool MonitorPaused(string monitor) { throw new Exception("native status"); }
    void ClearStoppedRecovery() {}
    static bool GetWindowRect(IntPtr handle, out RECT rect) { throw new Exception("native bounds read"); }
    bool enabled = true;
    List<Group> groups = new List<Group>();
    Dictionary<string, Group> active = new Dictionary<string,Group>();
    Task<bool> Settle() { return Task.FromResult(true); }
    void cancelMotion() {}
    int writes;
    Group requested;
    void Save() { writes++; }
    void RefreshStrip(string monitor) {}
    void Switch(Group g, bool focus, Dictionary<Member, Rectangle> origins) {
        if (!focus || origins.Count != 0) throw new Exception("unexpected switch");
        requested = g;
    }
    string Error = "";
    void Stop() { }
    // ORIGINAL_METHOD
    // ORIGINAL_PLANNING
    void CaptureDeparture(Member[] members) { /* ORIGINAL_OUTGOING */ }
    public static string CheckReentry() {
        var s=new StageSplitReference();
        var g=new Group { layoutPending=true, restoreStandalone=true };
        var old=new RECT(100,100,320,250);
        var tiled=new RECT(55,52,399,332);
        var manual=new RECT(260,192,581,391);
        var member=new Member {
            standalone=new Placement { length=1,show=1,flags=0,normal=old },
            layout=new Placement { length=1,show=1,flags=0,normal=tiled },
        };
        g.members.Add(member);
        if (!s.PrepareLayout(g).GetAwaiter().GetResult() || g.restoreStandalone
            || g.layoutPending || !member.layout.normal.Equals(old))
            throw new Exception("release did not use the saved layout exactly once");
        member.window.visible=new Placement { length=1,show=1,flags=0,normal=manual };
        s.CaptureDeparture(new[]{member});
        if (!s.PrepareLayout(g).GetAwaiter().GetResult() || !member.layout.normal.Equals(manual))
            throw new Exception("release ignored the manual placement on re-entry");
        return "remember_mode: first uses original; after move/resize, re-entry uses captured current bounds";
    }
    public static string Check(int n) {
        var s = new StageSplitReference();
        var source = new Group(); var spare = new Group(); spare.members.Add(new Member());
        for (var i=0;i<n;i++) source.members.Add(new Member());
        var picked=source.members[1]; s.groups.Add(source); s.groups.Add(spare);
        // Settle already completed, so the original async-void body runs inline.
        s.Split(source,picked);
        if (s.Error.Length!=0 || s.writes!=1 || s.requested==null
            || s.requested.members.Count!=1 || s.requested.members[0]!=picked
            || !s.requested.restoreStandalone || source.members.Count!=n-1
            || !source.layoutPending || source.restoreStandalone!=(n==2)
            || spare.restoreStandalone || spare.members.Count!=1)
            throw new Exception("release split bookkeeping mismatch");
        return String.Format("original_group={0}; survivor_restore={1}; detached_restore=True; spare_unchanged=True",n,source.restoreStandalone);
    }
}
'@
$compiled = $fixture.Replace('// ORIGINAL_METHOD', $method)
$compiled = $compiled.Replace('// ORIGINAL_PLANNING', $planning).Replace('/* ORIGINAL_OUTGOING */', $outgoing)
Add-Type -TypeDefinition $compiled
foreach ($n in 2,3) { [StageSplitReference]::Check($n) }
[StageSplitReference]::CheckReentry()
