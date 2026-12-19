"""Real workspace monitor controls and retained release protocol; synthetic host only."""
import sys

from playwright.sync_api import sync_playwright

from test_workspace_lamps import ORIGIN, resource
from test_workspace_matrix import reference_resource

LIVE={"id":"known-live","name":"当前屏","connected":True,"primary":True,"enabled":True,
      "top":True,"left":True,"right":True,"dock":True,"edge":"bottom","dockOffset":18,
      "bounds":{"x":-1920,"y":0,"width":1920,"height":1080}}
SAVED={"id":"known-offline","name":"保存的投影屏","connected":False,"primary":False,"enabled":True,
       "top":True,"left":True,"right":True,"dock":True,"edge":"left","dockOffset":32}


def run(browser, reference, separate=False):
    page=browser.new_page(viewport={"width":667,"height":480},device_scale_factor=1.5)
    page.set_default_timeout(4500)
    page.route("**/*",reference_resource if reference else resource)
    page.add_init_script("""
        window.chrome ??= {};chrome.webview=new EventTarget();window.sent=[];
        chrome.webview.postMessage=s=>{try{sent.push(JSON.parse(s));}catch{}};
        window.deliver=data=>chrome.webview.dispatchEvent(new MessageEvent('message',{data}));
    """)
    page.goto(ORIGIN+"workspace.html")
    page.wait_for_function("typeof PrismWorkspace==='object'")

    def show(monitors,revision=9):
        page.evaluate("""([monitors,revision])=>{deliver({type:'settings',snapshot:{theme:'Sky',textScale:130,
            glassOpacity:100,trafficLights:'left',monitors,commands:{},revision}});
          deliver({type:'page',page:'settings',section:'displays'});}""", [monitors,revision])

    show([LIVE,SAVED])
    offline=page.locator('.monitor-card[data-connected=false]')
    assert offline.count()==1 and "保存的投影屏" in offline.inner_text()
    assert "已断开" in offline.inner_text()
    assert offline.get_by_role("checkbox",name="Dock",exact=True).is_checked()
    assert offline.get_by_role("checkbox",name="Dock",exact=True).is_enabled()
    if not reference:
        side=offline.get_by_role("combobox",name="Dock 停靠位置")
        assert side.input_value()=="left"
        dock=offline.get_by_role("checkbox",name="Dock",exact=True)
        if separate:
            # Deliberately send one message, apply/ack it as the native host
            # does, and only then click the second control.
            side.select_option("right")
            page.wait_for_function("sent.some(m=>m.action==='settings')")
            first=page.evaluate("sent.find(m=>m.action==='settings').changes.monitors")
            assert [r.get("edits") for r in first]==[None,{"edge":{"from":"left","to":"right"}}],first
            show([LIVE,{**SAVED,"edge":"right"}],10)
            page.evaluate("deliver({type:'saved',scope:'settings',message:'已保存'})")
            dock.uncheck()
        else:
            # Two actual DOM change handlers in ONE DOM task. Two Playwright
            # calls are allowed to take longer than the 160 ms debounce and
            # do not deterministically exercise the batched-protocol case.
            page.evaluate("""([side,dock])=>{side.value='right';side.dispatchEvent(new Event('change',{bubbles:true}));
                 if(!dock.isConnected||!dock.checked)throw Error('unexpected checkbox state');dock.click();}""",
                [side.element_handle(),dock.element_handle()])
    else:
        offline.get_by_role("checkbox",name="Dock",exact=True).uncheck()
    expected_count=2 if separate else 1
    page.wait_for_function("count=>sent.filter(s=>s.action==='settings').length===count",arg=expected_count)
    messages=page.evaluate("sent.filter(s=>s.action==='settings')")
    assert [m["revision"] for m in messages]==([9,10] if separate else [9]),messages
    changes=messages[-1]["changes"]["monitors"]
    assert len(changes)==2 and changes[0]==LIVE and "edits" not in changes[0],changes
    offline_patch=changes[1]
    if not reference:
        expected={"dock":{"from":True,"to":False}}
        if not separate:expected["edge"]={"from":"left","to":"right"}
        assert offline_patch["edits"]==expected,offline_patch
    else:
        assert "edits" not in offline_patch and offline_patch["dock"] is False
    saved={**SAVED,"dock":False,"edge":"right"}
    show([LIVE,saved],11 if separate else 10)
    page.evaluate("deliver({type:'saved',scope:'settings',message:'已保存'})")
    assert not offline.get_by_role("checkbox",name="Dock",exact=True).is_checked()
    show([LIVE,{**saved,"connected":True,"bounds":{"x":0,"y":0,"width":1366,"height":768}}],12 if separate else 11)
    assert page.locator('.monitor-card[data-connected=false]').count()==0
    reconnected=page.locator(".monitor-card").nth(1)
    assert "已连接" in reconnected.inner_text() and "保存的投影屏" in reconnected.inner_text()
    assert not reconnected.get_by_role("checkbox",name="Dock",exact=True).is_checked()
    if not reference:
        assert reconnected.get_by_role("combobox",name="Dock 停靠位置").input_value()=="right"
    print(("2.0.1" if reference else "Rust")+(" separate acknowledged" if separate else " batched")+
          " offline monitor settings and synthetic reconnection passed",flush=True)
    page.close()


if __name__=="__main__":
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None)
        run(browser,True)
        run(browser,False)
        run(browser,False,separate=True)
        browser.close()
