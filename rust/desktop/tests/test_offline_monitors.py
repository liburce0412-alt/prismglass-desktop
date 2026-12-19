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


def run(browser, reference):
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

    def show(monitors):
        page.evaluate("""monitors=>{deliver({type:'settings',snapshot:{theme:'Sky',textScale:130,
            glassOpacity:100,trafficLights:'left',monitors,commands:{},revision:9}});
          deliver({type:'page',page:'settings',section:'displays'});}""", monitors)

    show([LIVE,SAVED])
    offline=page.locator('.monitor-card[data-connected=false]')
    assert offline.count()==1 and "保存的投影屏" in offline.inner_text()
    assert "已断开" in offline.inner_text()
    assert offline.get_by_role("checkbox",name="Dock",exact=True).is_checked()
    assert offline.get_by_role("checkbox",name="Dock",exact=True).is_enabled()
    if not reference:
        side=offline.get_by_role("combobox",name="Dock 停靠位置")
        assert side.input_value()=="left"
        # Issue two edits in the same pending patch; show they apply only to
        # the selected output and can combine without losing the first value.
        side.select_option("right")
        offline.get_by_role("checkbox",name="Dock",exact=True).uncheck()
    else:
        offline.get_by_role("checkbox",name="Dock",exact=True).uncheck()
    page.wait_for_function("sent.some(s=>s.action==='settings')")
    messages=page.evaluate("sent.filter(s=>s.action==='settings')")
    assert len(messages)==1 and messages[0]["revision"]==9,messages
    online,offline_patch=messages[0]["changes"]["monitors"]
    assert online==LIVE
    if not reference:
        assert offline_patch["edits"]=={"edge":{"from":"left","to":"right"},
                                        "dock":{"from":True,"to":False}},offline_patch
    else:
        assert "edits" not in offline_patch and offline_patch["dock"] is False
    saved={**SAVED,"dock":False,"edge":"right"}
    show([LIVE,saved])
    page.evaluate("deliver({type:'saved',scope:'settings',message:'已保存'})")
    assert not offline.get_by_role("checkbox",name="Dock",exact=True).is_checked()
    show([LIVE,{**saved,"connected":True,"bounds":{"x":0,"y":0,"width":1366,"height":768}}])
    assert page.locator('.monitor-card[data-connected=false]').count()==0
    reconnected=page.locator(".monitor-card").nth(1)
    assert "已连接" in reconnected.inner_text() and "保存的投影屏" in reconnected.inner_text()
    assert not reconnected.get_by_role("checkbox",name="Dock",exact=True).is_checked()
    if not reference:
        assert reconnected.get_by_role("combobox",name="Dock 停靠位置").input_value()=="right"
    print(("2.0.1" if reference else "Rust")+" offline monitor settings and synthetic reconnection passed",flush=True)
    page.close()


if __name__=="__main__":
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None)
        run(browser,True)
        run(browser,False)
        browser.close()
