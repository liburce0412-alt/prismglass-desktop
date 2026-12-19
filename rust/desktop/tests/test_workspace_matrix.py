"""Offline actual workbench assets, synthetic host snapshot only.
No Windows, settings persistence, IME service, file, application or network is used.
"""
import json
import mimetypes
import subprocess
import sys
from functools import lru_cache
from urllib.parse import urlsplit
from playwright.sync_api import sync_playwright
from test_workspace_lamps import resource, ORIGIN, ROOT


REFERENCE = "a299711d7e63a6f1386369b953f775635053fead"


@lru_cache(maxsize=None)
def release_asset(name):
    # Serve actual 2.0.1 web files. Do not apply Rust CSS, inject its title bar,
    # load a running user's installation, or navigate to an external service.
    if not name or "/" in name or "\\" in name or name in {".", ".."}:
        return None
    p = subprocess.run(["git", "show", REFERENCE + ":src/LiquidDesktop/" + name],
                       cwd=ROOT, capture_output=True)
    return p.stdout if p.returncode == 0 else None


def reference_resource(route):
    if not route.request.url.startswith(ORIGIN):
        return route.abort()
    name = urlsplit(route.request.url).path[1:]
    data = release_asset(name)
    if data is None:
        return route.fulfill(status=404)
    return route.fulfill(body=data, content_type=mimetypes.guess_type(name)[0] or "application/octet-stream")


def run(browser, w, h, scale, reference=False):
    page = browser.new_page(viewport={"width": w, "height": h}, device_scale_factor=1.5)
    errors = []
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.route("**/*", reference_resource if reference else resource)
    page.add_init_script("""window.chrome ??= {}; window.chrome.webview=new EventTarget();
        window.__messages=[]; window.chrome.webview.postMessage=s=>__messages.push(s);
        window.__errors=[];window.addEventListener('error',e=>__errors.push(e.message));""")
    page.goto(ORIGIN + "workspace.html")
    page.wait_for_function("typeof PrismWorkspace !== 'undefined' && typeof PrismApps !== 'undefined'")
    page.evaluate("""scale=>{chrome.webview.dispatchEvent(new MessageEvent('message',{data:{type:'settings',snapshot:{
       gridColumns:6,showLabels:true,textScale:scale,glassOpacity:100,liveGlassBackground:false,reducedMotion:true,
       trafficLights:'left',theme:'Sky',stageManager:false,monitors:[],desktopWidgets:[],photoCards:[],
       hotkey:'Ctrl+Alt+Space',commands:{},photoBusy:false,companionAvailable:false}}}));
       PrismWorkspace.open('settings')}""",scale)
    nav = page.locator('#settings-nav [data-page]')
    keys = nav.evaluate_all("es=>es.map(e=>e.dataset.page)")
    assert len(keys)==15 and len(set(keys))==15, keys
    pages = []
    for key in keys:
        b = page.locator('#settings-nav [data-page="'+key+'"]')
        b.click()
        title = page.locator('#settings-title').inner_text()
        assert title.strip() and b.inner_text().strip()==title.strip(), (key,title,b.inner_text())
        frame = page.locator('.settings-scroll')
        bounds = frame.evaluate("""el=>{el.scrollTop=el.scrollHeight;
            const atBottom=el.scrollHeight-el.scrollTop-el.clientHeight;
            return [el.scrollWidth-el.clientWidth,atBottom,el.scrollHeight,el.clientHeight]}""")
        assert bounds[0] <= 1 and bounds[1] <= 2, (key, w, h, scale, bounds)
        pages.append(key)
    page.evaluate("PrismWorkspace.open('apps')")
    page.add_script_tag(content=(ROOT/'tests/TestAppCenterUi.js').read_text())
    checks = page.evaluate("runAppCenterDragChecks()")
    assert len(checks)==16 and not errors, (len(checks),errors)
    page.evaluate("""()=>PrismApps.update({revision:42,categories:[],folders:[],entries:[
        {id:'fx-a',name:'计算器',search:'计算器 jisuanqi',initials:'jsq',order:0,exists:true,kind:'app'},
        {id:'fx-b',name:'便签',search:'便签 bianqian',initials:'bq',order:1,exists:true,kind:'app'}
    ]})""")
    search = page.locator('.apps-search')
    matches = page.locator('.apps-tile')
    for query in ['jsq','jisuanqi']:
        search.fill(query)
        page.wait_for_function("""()=>document.querySelectorAll('.apps-tile').length===1 &&
                                      document.querySelector('.apps-tile').dataset.appId==='fx-a'""")
    search.evaluate("""e=>{e.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}));
        e.value='便签';e.dispatchEvent(new InputEvent('input',{bubbles:true,isComposing:true}));}""")
    page.wait_for_timeout(210)  # > actual search debounce, only for negative assertion
    assert matches.count()==1 and matches.first.get_attribute('data-app-id')=='fx-a'
    search.evaluate("""e=>e.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true,data:'便签'}))""")
    page.wait_for_function("""()=>document.querySelector('.apps-tile')?.dataset.appId==='fx-b'""")
    matches.first.click()
    assert page.evaluate("""()=>__messages.filter(x=>typeof x==="string" && x.startsWith("{")).map(x=>JSON.parse(x)).some(x=>x.action==='apps' &&
        x.command==='open' && x.id==='fx-b' && x.revision===42)""")
    checks += ['pinyin initials', 'pinyin full spelling', 'synthetic composition suppresses partial searches',
               'committed Chinese search selects expected entry', 'activation emits expected revision and app ID']
    print(json.dumps({'tested':REFERENCE if reference else 'candidate','viewport':[w,h],'dpr':1.5,'text':scale,'settings':pages,
                      'appCenterCases':len(checks),'results':checks,'pageErrors':errors},ensure_ascii=False),flush=True)
    page.close()


if __name__=='__main__':
    import argparse
    args=argparse.ArgumentParser(description=__doc__)
    args.add_argument("chromium", nargs="?")
    args.add_argument("--reference",action="store_true",help="Use the actual git objects for the 2.0.1 web assets; run separately from the candidate")
    options=args.parse_args()
    if options.reference:
        subprocess.run(["git","cat-file","-e",REFERENCE+"^{commit}"],cwd=ROOT,check=True)
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=options.chromium,headless=True)
        for w,h in [(560,420),(667,480),(1000,720)]:
            for scale in [100,130]:
                run(browser,w,h,scale,options.reference)
        browser.close()
