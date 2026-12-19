using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

// A private, transparent, non-activating host for the installed workspace only.
// All coordinates reported by the JS probe are relative to this 1000 x 720 client.
sealed class InstalledWorkspace : Form
{
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern int GetDisplayConfigBufferSizes(uint flags, out uint paths, out uint modes);
    [DllImport("user32.dll")] static extern int QueryDisplayConfig(uint flags, ref uint paths, [Out] DisplayPath[] entries, ref uint modes, [Out] DisplayMode[] values, IntPtr topology);
    [DllImport("user32.dll")] static extern int DisplayConfigGetDeviceInfo(ref SourceName request);
    [StructLayout(LayoutKind.Explicit, Size=72)]
    struct DisplayPath {
        [FieldOffset(0)] public long adapter;
        [FieldOffset(8)] public uint source;
        [FieldOffset(36)] public uint technology;
    }
    [StructLayout(LayoutKind.Explicit, Size=64)] struct DisplayMode {}
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode, Pack=4)]
    struct SourceName {
        public uint type, size;
        public long adapter;
        public uint source;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string name;
    }

    static Screen InternalDisplay()
    {
        const uint activePaths = 2;
        uint count, modes;
        var diagnostics = new List<string>();
        int status = GetDisplayConfigBufferSizes(activePaths, out count, out modes);
        if (status == 0) {
            var paths = new DisplayPath[count];
            status = QueryDisplayConfig(activePaths, ref count, paths, ref modes, new DisplayMode[modes], IntPtr.Zero);
            if (status == 0) {
                for (int i=0; i<count; i++) {
                    var p = paths[i];
                    diagnostics.Add("technology " + p.technology);
                    // LVDS, embedded DisplayPort, embedded UDI or an internal output.
                    if (p.technology!=6 && p.technology!=11 && p.technology!=13 && p.technology!=0x80000000) continue;
                    var request = new SourceName { type=1, size=(uint)Marshal.SizeOf(typeof(SourceName)), adapter=p.adapter, source=p.source };
                    status = DisplayConfigGetDeviceInfo(ref request);
                    diagnostics.Add("name " + request.name);
                    if (status==0)
                        foreach (Screen screen in Screen.AllScreens)
                            if (screen.DeviceName.TrimEnd('\0')==request.name) return screen;
                }
            }
        }
        throw new InvalidOperationException("No active internal display found ("+status+"; "+String.Join(", ",diagnostics)+")");
    }

    const string origin = "https://prism-workspace.local/";
    readonly WebView2 web = new WebView2 { Dock=DockStyle.Fill };
    readonly JavaScriptSerializer json = new JavaScriptSerializer { MaxJsonLength=67108864 };
    readonly Screen monitor;
    readonly bool smokeTest;
    readonly string work = AppDomain.CurrentDomain.BaseDirectory;
    readonly List<object> captures = new List<object>();
    readonly string[] pages = "welcome startup appearance glass weather components launcher dock lyrics shortcuts displays performance npu companion updates apps".Split(' ');
    readonly string output;
    string failure;
    bool painted;
    protected override bool ShowWithoutActivation { get { return true; } }
    protected override CreateParams CreateParams {
        get {
            var p = base.CreateParams;
            p.ExStyle |= 0x08000080; // WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
            return p;
        }
    }

    InstalledWorkspace(string[] args)
    {
        output = args[0];
        smokeTest = args.Length > 4 && args[4]=="--smoke-test";
        monitor = smokeTest ? Screen.PrimaryScreen : InternalDisplay();
        AutoScaleMode = AutoScaleMode.None;
        ShowInTaskbar = false;
        FormBorderStyle = FormBorderStyle.None;
        StartPosition = FormStartPosition.Manual;
        Opacity = 0;
        var b = monitor.Bounds;
        Bounds = new Rectangle(b.Left + 16, b.Top + 80, 800, 680);
        Controls.Add(web);
        Shown += async delegate {
            try {
                await Run(args[1], args[2], args[3]);
                Environment.ExitCode = 0;
            } catch (Exception ex) {
                File.WriteAllText(Path.Combine(output,"error.txt"), ex.ToString());
            } finally {
                web.Dispose();
                Close();
            }
        };
    }

    [STAThread] static void Main(string[] args)
    {
        Environment.ExitCode = 1;
        try {
            SetProcessDpiAwarenessContext(new IntPtr(-4));
            SetThreadDpiAwarenessContext(new IntPtr(-4));
            Application.EnableVisualStyles();
            Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
            using (var target = new InstalledWorkspace(args)) Application.Run(target);
        } catch (Exception ex) {
            File.WriteAllText(Path.Combine(args[0],"error.txt"), ex.ToString());
        }
    }

    async Task<string> Evaluate(string script)
    {
        if (GetForegroundWindow()==Handle) throw new InvalidOperationException("Reference host took focus");
        if (failure!=null) throw new InvalidOperationException(failure);
        return await web.CoreWebView2.ExecuteScriptAsync(script);
    }

    async Task WaitFor(string script)
    {
        var deadline = DateTime.UtcNow.AddSeconds(10);
        while (await Evaluate(script)!="true") {
            if (DateTime.UtcNow>=deadline) throw new TimeoutException("Waiting for " + script);
            await Task.Delay(80);
        }
    }

    string appLayout;
    List<string> PublishFixture(string path)
    {
        var types = new List<string>();
        var messages = json.DeserializeObject(File.ReadAllText(path)) as object[];
        if (messages==null) throw new InvalidDataException("messages.json must be an array of workspace messages");
        foreach (var message in messages) {
            var data = (Dictionary<string,object>)message;
            var type = (string)data["type"];
            // Keep scene geometry and version untouched. Serve only the supplied wallpaper.
            if (type=="apps-layout") {
                data["type"]="layout";
                data["wallpaperFile"]="wallpaper.png";
                appLayout=json.Serialize(data);
                continue;
            }
            if (type=="layout") data["wallpaperFile"] = "wallpaper.png";
            if (type=="apps") {
                var snapshot = (Dictionary<string,object>)data["snapshot"];
                foreach (Dictionary<string,object> app in (object[])snapshot["entries"]) {
                    object value;
                    if (!app.TryGetValue("icon",out value) || !(value is string)) continue;
                    var url = ((string)value).Replace('\\','/');
                    if (!url.StartsWith("icons/",StringComparison.Ordinal)) continue;
                    var name = url.Substring(6);
                    if (name!=Path.GetFileName(name) || !File.Exists(Path.Combine(work,"web","icons",name)))
                        throw new InvalidDataException("Missing fixture icon: "+name);
                    // The installed app grid accepts absolute URLs and image data URLs.
                    app["icon"] = origin+"icons/"+Uri.EscapeDataString(name);
                }
            }
            types.Add(type);
            web.CoreWebView2.PostWebMessageAsJson(json.Serialize(data));
        }
        foreach (string name in new [] {"layout","settings","apps"})
            if (!types.Contains(name)) throw new InvalidDataException("Missing fixture message " + name);
        return types;
    }

    async Task CapturePage(string page)
    {
        if (page=="apps" && appLayout!=null) web.CoreWebView2.PostWebMessageAsJson(appLayout);
        string key = json.Serialize(page);
        if (await Evaluate("workspaceProbe.open("+key+")")!="true") throw new InvalidOperationException("Cannot open " + page);
        await WaitFor("workspaceProbe.ready("+key+")");
        await Task.Delay(350);
        if (await Evaluate("workspaceProbe.reset()")!="true") throw new InvalidOperationException("Cannot reset "+page);
        for (int segment=0; segment<64; segment++) {
            await Task.Delay(180);
            await WaitFor("workspaceProbe.ready("+key+")");
            string file = page + (segment==0 ? "" : "-scroll-"+segment.ToString("00")) + ".png";
            string result = await Evaluate("workspaceProbe.measure()");
            var item = json.DeserializeObject(result) as Dictionary<string,object>;
            if (item==null || (string)item["page"]!=page) throw new InvalidOperationException("Wrong page for "+file);
            var path = Path.Combine(output, file);
            // CapturePreview includes the fractional-DPI overdraw column beyond the
            // client. Ask WebView2's compositor for the physically visible area.
            var options = new {
                format="png", fromSurface=true, captureBeyondViewport=false,
                clip=new { x=0, y=0, width=ClientSize.Width*web.ZoomFactor, height=ClientSize.Height*web.ZoomFactor, scale=1 }
            };
            string captured = await web.CoreWebView2.CallDevToolsProtocolMethodAsync("Page.captureScreenshot",json.Serialize(options));
            var reply = (Dictionary<string,object>)json.DeserializeObject(captured);
            File.WriteAllBytes(path,Convert.FromBase64String((string)reply["data"]));
            using (var image = Image.FromFile(path))
                if (image.Width!=1000 || image.Height!=720) throw new InvalidOperationException("Unexpected PNG size: "+image.Size);
            item.Add("file",file);
            item.Add("segment",segment);
            captures.Add(item);
            var more = await Evaluate("workspaceProbe.next()");
            if (more=="false") return;
            if (more!="true") throw new InvalidOperationException("Invalid scroll position for "+file);
        }
        throw new InvalidOperationException("Could not reach bottom of " + page);
    }

    async Task Run(string fixture, string probe, string build)
    {
        // WinForms may have created its initial handle at the primary DPI.
        // Give WebView2 and WinForms a real size transition before checking
        // DPI, as in the surface reference host. No page is loaded yet.
        var area = monitor.Bounds;
        var requested = new Rectangle(area.Left+(area.Width-1000)/2,area.Top+(area.Height-720)/2,1000,720);
        var env = await CoreWebView2Environment.CreateAsync(null, Path.Combine(work, "profile"));
        await web.EnsureCoreWebView2Async(env);
        Bounds = requested;
        await Task.Yield();
        uint dpi = GetDpiForWindow(Handle);
        if (Screen.FromHandle(Handle).DeviceName!=monitor.DeviceName || (!smokeTest && dpi!=144) || ClientSize!=new Size(1000,720) || Bounds!=requested)
            throw new InvalidOperationException("Expected "+monitor.DeviceName+" at "+requested+", got "+Screen.FromHandle(Handle).DeviceName+" at "+Bounds+", "+dpi+" DPI, "+ClientSize);
        var core = web.CoreWebView2;
        core.Settings.IsZoomControlEnabled = false;
        core.Settings.IsStatusBarEnabled = false;
        core.Settings.IsNonClientRegionSupportEnabled = true;
        core.SetVirtualHostNameToFolderMapping("prism-workspace.local",Path.Combine(work,"web"),CoreWebView2HostResourceAccessKind.DenyCors);
        core.NavigationStarting += (s,e) => e.Cancel = e.Uri!=origin+"workspace.html";
        core.NewWindowRequested += (s,e) => e.Handled = true;
        core.AddWebResourceRequestedFilter("*",CoreWebView2WebResourceContext.All);
        core.WebResourceRequested += (s,e) => {
            string url = e.Request.Uri;
            if (!url.StartsWith(origin,StringComparison.Ordinal) && !url.StartsWith("data:",StringComparison.Ordinal) && !url.StartsWith("blob:"+origin,StringComparison.Ordinal))
                e.Response = env.CreateWebResourceResponse(null,403,"Offline fixture","");
        };
        core.ProcessFailed += (s,e) => failure = e.ProcessFailedKind.ToString();
        core.WebMessageReceived += (s,e) => {
            if (e.Source!=origin+"workspace.html") return;
            string message = e.TryGetWebMessageAsString();
            if (message=="painted") painted = true;
            if (message.StartsWith("error:", StringComparison.Ordinal)) failure = message;
        };
        await core.AddScriptToExecuteOnDocumentCreatedAsync("window.addEventListener('error', e => chrome.webview.postMessage('error:'+e.message+' at line '+e.lineno));");
        web.Source = new Uri(origin+"workspace.html");
        await WaitFor("!!(window.PrismWorkspace && window.PrismApps)");
        var scale = new WebViewPixelScale(web,null);
        for (int i=0; i<5; i++) {
            await scale.SyncAsync(true);
            await Task.Delay(120);
            // A 1000 px client at 150% is 666.66... logical units; Chromium
            // can round this to 667 then report 1001 CSS pixels at 2/3 zoom.
            // Leave this installed behavior intact. Validate PNG dimensions below.
            if (await Evaluate("Math.abs(devicePixelRatio-1)<.001 && Math.abs(innerWidth-1000)<=1 && innerHeight===720")=="true") break;
            if (i==4) {
                string observed = await Evaluate("[devicePixelRatio,innerWidth,innerHeight]");
                throw new InvalidOperationException("Incorrect DPR or viewport "+observed+" at zoom "+web.ZoomFactor+", WebView client "+web.ClientSize);
            }
        }
        var messages = PublishFixture(fixture);
        await WaitFor("!!PrismWorkspace.state.settings");
        if (await Evaluate(File.ReadAllText(probe))!="true") throw new InvalidOperationException("Cannot start measurement script");
        foreach (string page in pages) await CapturePage(page);
        if (!painted || failure!=null) throw new InvalidOperationException(failure ?? "Glass renderer never painted");
        var b = monitor.Bounds;
        var report = new {
            build, smokeTest, webview2=env.BrowserVersionString, messages, painted, zoom=web.ZoomFactor, rasterization=scale.RasterizationScale,
            monitor=new { name=monitor.DeviceName, width=b.Width, height=b.Height, dpi },
            client=new { width=ClientSize.Width, height=ClientSize.Height }, captures
        };
        File.WriteAllText(Path.Combine(output,"measurements.json"), json.Serialize(report));
    }
}
