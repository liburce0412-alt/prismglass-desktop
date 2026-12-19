# Run the pinned release's actual Split method with an in-memory non-active
# source group. Unexpected window/foreground operations throw; no Win32 calls.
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
$fixture = @'
using System;
using System.Collections.Generic;
using System.Threading.Tasks;
public sealed class StageSplitReference {
    internal sealed class Window { internal long handle = 1; }
    internal sealed class Member { internal Window window = new Window(); internal int layout = 0; }
    internal sealed class Group {
        internal string monitor = "fixture", layoutNotice = "prior";
        internal bool restoreStandalone = false, layoutPending = false;
        internal List<Member> members = new List<Member>();
    }
    struct RECT { public int l,t,r,b; public RECT(int v) { l=t=r=b=v; } }
    struct Rectangle { public static Rectangle FromLTRB(int l,int t,int r,int b) { throw new Exception("native origin read"); } }
    static class DockBackend { public static bool Valid(Window w) { throw new Exception("native validity read"); } }
    static class NativeWindowMotion { public static bool IsIconic(IntPtr h) { throw new Exception("native visibility read"); } }
    int Read(Window w) { throw new Exception("native placement read"); }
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
Add-Type -TypeDefinition ($fixture.Replace('// ORIGINAL_METHOD', $method))
foreach ($n in 2,3) { [StageSplitReference]::Check($n) }
