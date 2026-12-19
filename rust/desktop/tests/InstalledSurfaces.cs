using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

// Invisible WebView2 reference host. Only the installed static assets and the
// generated Rust reference scene are exposed to this offline origin.
sealed class InstalledSurfaces : Form {
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    const string origin="https://prism-surfaces.local/";
    readonly JavaScriptSerializer json=new JavaScriptSerializer { MaxJsonLength=64*1024*1024 };
    readonly string root=AppDomain.CurrentDomain.BaseDirectory;
    readonly WebView2 web=new WebView2 { Dock=DockStyle.Fill, DefaultBackgroundColor=Color.Transparent };
    readonly List<object> captures=new List<object>();
    readonly string[] args;
    readonly Dictionary<string,object> fixture;
    readonly Rectangle monitor;
    readonly int dpi;
    string failure;
    string expected;
    bool ready;

    protected override bool ShowWithoutActivation {get {return true;}}
    protected override CreateParams CreateParams {get {
        var p=base.CreateParams;
        p.ExStyle|=0x08000080; // WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
        return p;
    }}
    string PathFor(string name) {return Path.Combine(args[0],args[4]+"-"+name);}
    InstalledSurfaces(string[] parameters) {
        args=parameters;
        fixture=(Dictionary<string,object>)json.DeserializeObject(File.ReadAllText(args[1]));
        var area=((object[])fixture["screen"]).Select(n=>Convert.ToInt32(n)).ToArray();
        dpi=Convert.ToInt32(fixture["dpi"]);
        monitor=new Rectangle(area[0],area[1],area[2],area[3]);
        if(!Screen.AllScreens.Any(s=>s.Bounds==monitor))throw new InvalidOperationException("Fixture monitor missing: "+monitor);
        AutoScaleMode=AutoScaleMode.None;
        FormBorderStyle=FormBorderStyle.None;
        StartPosition=FormStartPosition.Manual;
        ShowInTaskbar=false;
        Opacity=0;
        Bounds=new Rectangle(monitor.Left+16,monitor.Top+80,800,680);
        Controls.Add(web);
        Shown+=async delegate {
            try {
                await Run();
                Environment.ExitCode=0;
            } catch(Exception e) {
                File.WriteAllText(PathFor("error.txt"),e.ToString());
            } finally {web.Dispose();Close();}
        };
    }
    [STAThread] static void Main(string[] args) {
        Environment.ExitCode=1;
        try {
            SetThreadDpiAwarenessContext(new IntPtr(-4));
            Application.EnableVisualStyles();
            Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
            using(var host=new InstalledSurfaces(args))Application.Run(host);
        } catch(Exception e) {File.WriteAllText(Path.Combine(args[0],args[4]+"-error.txt"),e.ToString());}
    }
    async Task<string> Evaluate(string script) {
        if(GetForegroundWindow()==Handle)throw new InvalidOperationException("Reference host took focus");
        if(failure!=null)throw new InvalidOperationException(failure);
        return await web.CoreWebView2.ExecuteScriptAsync(script);
    }
    async Task WaitFor(string script) {
        var until=DateTime.UtcNow.AddSeconds(9);
        while(await Evaluate(script)!="true"){
            if(DateTime.UtcNow>=until) throw new TimeoutException(expected+" waiting for "+script+" last "+await Evaluate("[innerWidth,innerHeight,devicePixelRatio,document.body.dataset]"));
            await Task.Delay(45);
        }
    }
    void Send(object message){web.CoreWebView2.PostWebMessageAsJson(json.Serialize(message));}

    async Task CapturePage(string id,Rectangle crop,int x,int y,bool nested=false) {
        var key=json.Serialize(id);
        if(nested){
            if(await Evaluate("surfaceProbe.detail("+key+")")!="true")throw new InvalidOperationException("Missing detail "+id);
            if(id=="right-files"){
                var entries=new [] {"桌面","文档","下载","C 盘","D 盘"}.Select(name=>new {name,path=name,directory=true}).ToArray();
                Send(new {type="page",append=false,entries,path="",canBack=false,more=false});
            }
        } else if(id.StartsWith("life-")){
            if(await Evaluate("surfaceProbe.life("+key+")")!="true")throw new InvalidOperationException("Missing life page "+id);
        } else if(id.StartsWith("left-")){
            var mode=id.Substring(5);
            if(mode=="performance")mode="system";
            if(mode=="garden")mode="life";
            Send(new {type="open",mode});
        } else if(id.StartsWith("right-")){
            Send(new {type="expanded",value=true,mode=id.Substring(6),pinned=true});
        } else if(await Evaluate("surfaceProbe.change("+key+")")!="true"){
            throw new InvalidOperationException("Island did not accept "+id);
        }
        await WaitFor("surfaceProbe.ready("+key+")");
        await Task.Delay(300);
        await WaitFor("surfaceProbe.ready("+key+")");
        var result=await Evaluate("surfaceProbe.measure("+key+","+x+","+y+")");
        var record=json.DeserializeObject(result) as Dictionary<string,object>;
        if(record==null)throw new InvalidOperationException("Missing measurements for "+id);
        var options=new {
            format="png",fromSurface=true,captureBeyondViewport=false,
            clip=new {x=0,y=0,width=ClientSize.Width*web.ZoomFactor,height=ClientSize.Height*web.ZoomFactor,scale=1}
        };
        var data=await web.CoreWebView2.CallDevToolsProtocolMethodAsync("Page.captureScreenshot",json.Serialize(options));
        var value=(Dictionary<string,object>)json.DeserializeObject(data);
        var file=PathFor(id+".png");
        File.WriteAllBytes(file,Convert.FromBase64String((string)value["data"]));
        using(var image=new Bitmap(file)){
            if(image.Size!=ClientSize)throw new InvalidOperationException("Unexpected PNG "+image.Size+" vs "+ClientSize);
            using(var part=image.Clone(crop,image.PixelFormat))part.Save(PathFor(id+"-crop.png"),System.Drawing.Imaging.ImageFormat.Png);
        }
        record.Add("crop",new [] {crop.X,crop.Y,crop.Width,crop.Height});
        record.Add("client",new [] {x,y,ClientSize.Width,ClientSize.Height});
        record.Add("zoom",web.ZoomFactor);
        captures.Add(record);
    }

    async Task LoadModule(string module,string labels) {
        bool top=module=="island", shelf=module=="shelf";
        var q=top?Math.Min(1.25,Math.Max(.8,dpi/96.0)):Math.Min(1.25,Math.Max(.5,Math.Min((monitor.Height-240)/680.0,(monitor.Width-48)/852.0)));
        int w=top?monitor.Width-48:(int)Math.Ceiling((shelf?512:852)*q);
        int h=(int)Math.Ceiling((top?328:shelf?620:680)*q);
        int x=top?24:shelf?monitor.Width-w-16:16;
        int y=top?2:Math.Max(72,(monitor.Height-(int)(680*q))/2);
        Bounds=new Rectangle(monitor.Left+x,monitor.Top+y,w,h);
        if(GetDpiForWindow(Handle)!=dpi || Screen.FromHandle(Handle).Bounds!=monitor || ClientSize!=new Size(w,h))
            throw new InvalidOperationException("Display, DPI or client geometry changed: "+Bounds+" at "+GetDpiForWindow(Handle));
        ready=false;
        expected=origin+module+".html";
        web.Source=new Uri(expected);
        var until=DateTime.UtcNow.AddSeconds(9);
        while(!ready){
            if(failure!=null)throw new InvalidOperationException(failure);
            if(DateTime.UtcNow>=until)throw new TimeoutException("Missing ready event from "+expected);
            await Task.Delay(80);
        }
        var pixels=new WebViewPixelScale(web,null);
        for(int i=0;i<5;i++){
            await pixels.SyncAsync(true);
            await Task.Delay(120);
            if(await Evaluate("Math.abs(devicePixelRatio-1)<.001 && Math.abs(innerWidth-"+w+")<=1 && Math.abs(innerHeight-"+h+")<=1")=="true")break;
            if(i==4)throw new InvalidOperationException("Wrong web viewport "+await Evaluate("[innerWidth,innerHeight,devicePixelRatio]"));
        }
        if(await Evaluate(File.ReadAllText(args[2]))!="true")throw new InvalidOperationException("Missing probe script");
        var wallpaper=args[4];
        var theme=(string)fixture["theme"];
        Send(new {type="layout",theme,scale=q,paused=false,x,y,width=shelf?w:monitor.Width,height=shelf?h:monitor.Height,
            sceneWidth=monitor.Width,sceneHeight=monitor.Height,viewWidth=w,viewHeight=h,originX=x,originY=y,
            wallpaper,wallpaperFile="wallpaper.png",preview=false});
        Send(new {type="preferences",snapshot=new {textScale=100,glassOpacity=100,reducedMotion=true,layoutLocked=false}});
        var leftCardOrder="network Weather Music Focus Folders Tools System Life".Split(' ');
        if(shelf){
            Send(new {type="local-state",state=new {tasks=new object[0],links=new object[0],countdownTitle="",countdownDate="",leftCardOrder}});
            Send(new {type="notes",text=""});
            Send(new {type="quota",snapshot=new {state="empty",fetchedAt=0},busy=false});
        } else {
            if(top){
                Send(new {type="power",available=fixture["power"]!=null,percent=fixture["power"],plugged=fixture["plugged"]});
                Send(new {type="status",disk=fixture["disk"]});
            } else {
                Send(new {type="visibility",leftCardOrder,hiddenLeftCards=new string[0]});
                Send(new {type="data",battery=new {percent=fixture["power"],present=fixture["power"]!=null,plugged=fixture["plugged"],charging=false,history=new object[0]},
                    network=new {connected=true,name="Wi-Fi",wifi=true,speed=300,receive=300,transmit=300,signal=80}});
            }
            Send(new {type="widgets",focus=new {available=true,remaining=1500,total=1500,deadline=0,completed=0},
                music=new {title="等待播放",artist="",cover=""},
                weather=new {ready=false},sourceStatus=new {weather=new {available=false}},
                system=new {cpu=fixture["cpu"],ram=fixture["ram"],down=0,up=0},
                lyrics=new {enabled=false,online=false,offsetMs=0,status=""}});
        }
        var cut=top?new Rectangle(4,12,w-8,(int)Math.Ceiling(312*q)):
            new Rectangle((int)(4*q),(int)(4*q),(int)Math.Ceiling((shelf?504:472)*q),(int)Math.Ceiling((shelf?612:668)*q));
        foreach(var label in labels.Split(' ')){
            await CapturePage((top?"top-":shelf?"right-":"left-")+label,cut,x,y);
            if(label=="music")foreach(var detail in new [] {"lyrics","style","motion"})await CapturePage("left-"+detail,cut,x,y,true);
            if(label=="manage")foreach(var detail in new [] {"trail","rightcards","leftcards","files"})await CapturePage("right-"+detail,cut,x,y,true);
        }
        if(module=="sidedock"){
            foreach(var tab in new [] {"garden","gallery","quote"}){
                await CapturePage("life-"+tab,cut,x,y);
                if(tab=="garden")await CapturePage("life-gardentools",cut,x,y,true);
            }
            await CapturePage("left-both",new Rectangle(cut.X,cut.Y,(int)Math.Ceiling(840*q),cut.Height),x,y);
        }
    }
    async Task Run() {
        var env=await CoreWebView2Environment.CreateAsync(null,Path.Combine(root,"profile-"+args[4]));
        await web.EnsureCoreWebView2Async(env);
        var core=web.CoreWebView2;
        core.Settings.IsZoomControlEnabled=false;
        core.Settings.IsStatusBarEnabled=false;
        core.SetVirtualHostNameToFolderMapping("prism-surfaces.local",Path.Combine(root,"web"),CoreWebView2HostResourceAccessKind.DenyCors);
        core.NavigationStarting+=(s,e)=>e.Cancel=e.Uri!=expected;
        core.NewWindowRequested+=(s,e)=>e.Handled=true;
        core.AddWebResourceRequestedFilter("*",CoreWebView2WebResourceContext.All);
        core.WebResourceRequested+=(s,e)=>{
            var url=e.Request.Uri;
            if(!url.StartsWith(origin,StringComparison.Ordinal) && !url.StartsWith("data:",StringComparison.Ordinal) && !url.StartsWith("blob:"+origin,StringComparison.Ordinal))
                e.Response=env.CreateWebResourceResponse(null,403,"Offline reference","");
        };
        core.ProcessFailed+=(s,e)=>failure=e.ProcessFailedKind.ToString();
        core.WebMessageReceived+=(s,e)=>{
            if(e.Source!=expected)return;
            var message=e.TryGetWebMessageAsString();
            if(message=="ready")ready=true;
            if(message.StartsWith("error:",StringComparison.Ordinal))failure=message;
        };
        await core.AddScriptToExecuteOnDocumentCreatedAsync("window.addEventListener('error',e=>chrome.webview.postMessage('error:'+e.message+' at '+e.filename+':'+e.lineno));");
        await LoadModule("sidedock","network battery weather music focus folders tools performance garden");
        await LoadModule("shelf","quota notes tasks countdown links calculator manage");
        await LoadModule("island","bar pill expanded");
        var report=new {build=args[3],webview2=env.BrowserVersionString,dpi,screen=fixture["screen"],theme=fixture["theme"],captures};
        File.WriteAllText(PathFor("measurements.json"),json.Serialize(report));
    }
}
