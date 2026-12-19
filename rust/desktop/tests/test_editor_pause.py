"""Test the embedded editor's real frame loop without a desktop or real wallpaper.
Run: python rust/desktop/tests/test_editor_pause.py [path-to-chromium]
Set PRISM_TEST_CPU_THROTTLE=4 to simulate a slower CI scheduler.
"""
import os
import sys

from playwright.sync_api import sync_playwright

from test_material_pixels import wallpaper
from test_workspace_lamps import ORIGIN, resource

STATS = """()=>{const w=document.getElementById('glass-editor')?.contentWindow;
    const l=w?.GlassLab,s=l?.getState();
    return s?.ready ? [l.stats.frames,l.stats.sceneUploads,s.options.motion,s.options.interaction,
        !!s.framePending,w.document.getElementById('reduce-motion').checked] : null;}"""


def verify(browser):
    page = browser.new_page(viewport={"width": 700, "height": 480})
    throttle = int(os.environ.get("PRISM_TEST_CPU_THROTTLE", "1"))
    if throttle > 1:
        page.context.new_cdp_session(page).send("Emulation.setCPUThrottlingRate", {"rate": throttle})

    def serve(r):
        if r.request.url.startswith(ORIGIN + "wallpaper.png?"):
            return r.fulfill(content_type="image/png", body=wallpaper())
        return resource(r)

    page.route("**/*", serve)
    page.add_init_script("""window.chrome ??= {}; window.chrome.webview = new EventTarget();
        window.chrome.webview.postMessage=()=>{};
        if(window!==top){
            window.observedEditorEchoes=[];
            addEventListener('message',e=>{
                if(e.source===parent&&e.origin===location.origin&&e.data?.type==='glass-editor-state'){
                    observedEditorEchoes.push([e.data.settings.glassStyle,e.data.status?.state]);
                }
            });
        }else{
            const raf=requestAnimationFrame.bind(window), held=[];
            window.requestAnimationFrame=callback=>raf(t=>{
                if(window.holdWorkspaceRaf)held.push(callback);else callback(t);
            });
            window.releaseWorkspaceRaf=()=>{
                window.holdWorkspaceRaf=false;
                held.splice(0).forEach(raf);
            };
        }""")
    page.goto(ORIGIN + "workspace.html")
    page.wait_for_function("typeof window.PrismWorkspace==='object'", polling=40)
    page.evaluate("""()=>{ const send=PrismWorkspace.receive;
        send({type:'layout',theme:'Sky',width:700,height:480,wallpaper:42,paused:false});
        send({type:'settings',snapshot:{theme:'Sky',glassStyle:'I',glassOpacity:100,reducedMotion:false,manualPaused:false}});
        send({type:'page',page:'settings',section:'glass'}); }""")

    def set_flags(reduced=False, manual=False, paused=False):
        page.evaluate("""([reduced,manual,pause])=>{
           PrismWorkspace.receive({type:'layout',theme:'Sky',width:700,height:480,wallpaper:42,paused:pause});
           PrismWorkspace.receive({type:'settings',snapshot:{theme:'Sky',glassStyle:'I',glassOpacity:100,
              reducedMotion:reduced,manualPaused:manual}}); }""", [reduced, manual, paused])

    def wait_idle(label, before):
        try:
            # Timer polling is intentional: one scenario throttles only parent RAF.
            page.wait_for_function(f"""before=>{{ const s=({STATS})();
                return s&&s[0]>before&&!s[2]&&s[3]===0&&!s[4]&&s[5]; }}""", arg=before, polling=40)
        except Exception as error:
            raise AssertionError(f"{label}: not idle (before={before}; current={page.evaluate(STATS)})") from error

    def check_idle(label, before, during=None, one_paint=False):
        wait_idle(label, before)
        a = page.evaluate(STATS)
        if one_paint:
            assert a[0] - before == 1, (label, before, a)
        if during is not None:
            during()
        assert_quiet(label, a)

    def assert_quiet(label, a):
        page.wait_for_timeout(500)
        b = page.evaluate(STATS)
        delta = [b[0] - a[0], b[1] - a[1]]
        assert delta == [0, 0] and b[2:] == [False, 0, False, True], (label, delta, b)
        print(f"{label}: 0 frames / 0 uploads in 500 ms", flush=True)

    def check_running():
        ready = f"()=>{{const s=({STATS})();return s&&s[2]&&s[3]===1&&!s[5];}}"
        page.wait_for_function(ready, polling=40)
        a = page.evaluate(STATS)
        page.wait_for_function(f"""([frames,uploads])=>{{const s=({STATS})();
            return s&&s[0]>frames&&s[1]>uploads&&s[2]&&s[3]===1&&!s[5];}}""", arg=a[:2], polling=40)

    check_running()
    frame = page.frame_locator("#glass-editor")
    for index, kind in enumerate(["reduced", "manual", "runtime-pause"]):
        a = page.evaluate(STATS)[0]
        set_flags(kind == "reduced", kind == "manual", kind == "runtime-pause")
        check_idle(kind, a)
        # Paint exactly once for the interactive change. Deliver the real parent
        # echo only after that frame commits and the idle sample has begun.
        page.evaluate("holdWorkspaceRaf=true")
        a = page.evaluate(STATS)[0]
        preset = "F" if index % 2 == 0 else "G"
        frame.locator("#edit-preset").select_option(preset)
        assert frame.locator("#preview-panel").get_attribute("data-glass-preset") == preset
        page.wait_for_function("key=>PrismWorkspace.state.sent?.glassStyle===key", arg=preset, polling=40)
        echo_count = frame.locator("body").evaluate("el=>el.ownerDocument.defaultView.observedEditorEchoes.length")

        def confirm_identical_preset():
            page.evaluate("releaseWorkspaceRaf()")
            echoed = """([style,start,status])=>document.getElementById('glass-editor').contentWindow
                .observedEditorEchoes.slice(start).some(m=>m[0]===style&&m[1]===status)"""
            page.wait_for_function(echoed, arg=[preset, echo_count, "saving"], polling=40)
            page.evaluate("""key=>{const send=PrismWorkspace.receive;
                send({type:'settings',snapshot:{...PrismWorkspace.state.settings,glassStyle:key}});
                send({type:'saved',scope:'settings',message:'已保存'}); }""", preset)
            page.wait_for_function(echoed, arg=[preset, echo_count, ""], polling=40)
            assert frame.locator("#editor-save-status").text_content() == "已同步到桌面"

        check_idle(f"{kind} after preset edit + identical host echo", a, confirm_identical_preset, one_paint=True)
        a = page.evaluate(STATS)[0]
        page.evaluate("""()=>PrismWorkspace.receive({type:'settings',snapshot:{
            ...PrismWorkspace.state.settings,glassStyle:'H'}})""")
        check_idle(f"{kind} after genuine external preset", a, one_paint=True)
        assert frame.locator("#preview-panel").get_attribute("data-glass-preset") == "H"
        set_flags()
        check_running()

    # Emulate the parent no longer forwarding a change (occluded or throttled
    # WebView); prove the editor actually responds without its parent RAF.
    page.evaluate("holdWorkspaceRaf=true")
    a = page.evaluate(STATS)[0]
    page.emulate_media(reduced_motion="reduce")
    frame.locator("body").evaluate("""el=>{if(!el.ownerDocument.defaultView.matchMedia(
        '(prefers-reduced-motion: reduce)').matches)throw Error('Missing child MQL change');}""")
    check_idle("OS reduced motion (parent RAF held)", a)
    page.emulate_media(reduced_motion="no-preference")
    check_running()
    page.evaluate("releaseWorkspaceRaf()")

    a = page.evaluate(STATS)[0]
    frame.locator("#reduce-motion").press("Space")
    check_idle("local reduce motion", a)
    # Check both real policy messages reached the editor via the disabled state.
    # Turning off one reason is a UI change, not a paint, while another still applies.
    for manual, label in [(True, "local reduce motion + host pause"),
                          (False, "local reduce motion after host resume")]:
        a = page.evaluate(STATS)
        set_flags(manual=manual)
        page.wait_for_function("""expected=>document.getElementById('glass-editor').contentDocument
            .getElementById('reduce-motion').disabled===expected""", arg=manual, polling=40)
        assert_quiet(label, a)
    page.emulate_media(reduced_motion="reduce")
    page.emulate_media(reduced_motion="no-preference")
    assert frame.locator("#reduce-motion").is_checked()
    frame.locator("#reduce-motion").press("Space")
    check_running()
    print("Unpause resumed only eligible animation; static edits and local reduce-motion preference survived.")
    page.close()


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None,headless=True,
            args=["--use-gl=angle","--use-angle=swiftshader","--enable-unsafe-swiftshader"])
        verify(browser)
        browser.close()
