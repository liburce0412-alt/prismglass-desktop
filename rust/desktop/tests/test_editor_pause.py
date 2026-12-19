"""Test the embedded editor's real frame loop without a desktop or real wallpaper.
Run: python rust/desktop/tests/test_editor_pause.py [path-to-chromium]
"""
import sys

from playwright.sync_api import sync_playwright

from test_material_pixels import wallpaper
from test_workspace_lamps import ORIGIN, resource


def verify(browser):
    page = browser.new_page(viewport={"width":700,"height":480})
    def serve(r):
        if r.request.url.startswith(ORIGIN+"wallpaper.png?"):
            return r.fulfill(content_type="image/png", body=wallpaper())
        return resource(r)
    page.route("**/*",serve)
    page.add_init_script("""window.chrome ??= {}; window.chrome.webview = new EventTarget();
        window.chrome.webview.postMessage=()=>{};""")
    page.goto(ORIGIN+"workspace.html")
    page.wait_for_function("typeof window.PrismWorkspace==='object'")
    page.evaluate("""()=>{ const send=PrismWorkspace.receive;
        send({type:'layout',theme:'Sky',width:700,height:480,wallpaper:42,paused:false});
        send({type:'settings',snapshot:{theme:'Sky',glassStyle:'I',glassOpacity:100,reducedMotion:false,manualPaused:false}});
        send({type:'page',page:'settings',section:'glass'}); }""")
    page.wait_for_function("document.getElementById('glass-editor')?.contentWindow?.GlassLab?.getState()?.ready===true")
    def stats():
        return page.evaluate("""()=>{const l=document.getElementById('glass-editor').contentWindow.GlassLab;
            return [l.stats.frames,l.stats.sceneUploads,l.getState().options.motion,l.getState().options.interaction]}""")
    def set_flags(reduced=False,manual=False,paused=False):
        page.evaluate("""([reduced,manual,pause])=>{
           PrismWorkspace.receive({type:'layout',theme:'Sky',width:700,height:480,wallpaper:42,paused:pause});
           PrismWorkspace.receive({type:'settings',snapshot:{theme:'Sky',glassStyle:'I',glassOpacity:100,
              reducedMotion:reduced,manualPaused:manual}}); }""",[reduced,manual,paused])
    def sample(after=500):
        # Count renderer submissions/uploads, not browser repaint or hardware time.
        page.wait_for_timeout(300)
        a=stats()
        page.wait_for_timeout(after)
        b=stats()
        return (b[0]-a[0],b[1]-a[1]),b[2:]
    def check_running():
        page.wait_for_function("""()=>{const l=document.getElementById('glass-editor')?.contentWindow?.GlassLab;
            return l?.getState()?.ready && l.stats.frames>0 && l.getState().options.motion;}""")
        delta,options=sample()
        assert min(delta)>0 and options==[True,1],(delta,options)
    check_running()
    for kind in ["reduced", "manual", "runtime-pause"]:
        set_flags(kind=="reduced",kind=="manual",kind=="runtime-pause")
        delta,options=sample()
        print(f"{kind}: {delta[0]} frames / {delta[1]} uploads in 500 ms; motion,interaction={options}",flush=True)
        assert delta==(0,0) and options==[False,0], f"visible embedded editor ignored {kind}"
        # User can edit while animation is stopped; repaint once without starting an idle loop.
        frame=page.frame_locator("#glass-editor")
        frame.locator("#edit-preset").select_option("F")
        assert frame.locator("#preview-panel").get_attribute("data-glass-preset")=="F"
        assert sample()[0]==(0,0)
        set_flags()
        check_running()
    page.emulate_media(reduced_motion="reduce")
    assert sample()==((0,0),[False,0])
    print("OS reduced motion: 0 frames / 0 uploads; dynamic preview disabled.")
    page.emulate_media(reduced_motion="no-preference")
    check_running()
    frame=page.frame_locator("#glass-editor")
    frame.locator("#reduce-motion").press("Space")
    set_flags(manual=True)
    assert sample()==((0,0),[False,0])
    set_flags()
    assert frame.locator("#reduce-motion").is_checked()
    assert sample()==((0,0),[False,0]), "host overrode the local reduce-motion choice"
    print("Unpause resumed only eligible animation; static edits and local reduce-motion preference survived.")
    page.close()


if __name__=="__main__":
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None,headless=True,
            args=["--use-gl=angle","--use-angle=swiftshader","--enable-unsafe-swiftshader"])
        verify(browser)
        browser.close()
