"""Real workspace OCR button lifecycle with synthetic replies; no OCR or screen read."""
import sys

from playwright.sync_api import sync_playwright

from test_workspace_lamps import ORIGIN, resource


def verify(browser):
    page=browser.new_page(viewport={"width":667,"height":480},device_scale_factor=1.5)
    page.route("**/*",resource)
    page.add_init_script("""
        window.chrome ??= {}; chrome.webview=new EventTarget(); window.sent=[];
        chrome.webview.postMessage=s=>{try{sent.push(JSON.parse(s));}catch{}};
        window.deliver=data=>chrome.webview.dispatchEvent(new MessageEvent('message',{data}));
    """)
    page.goto(ORIGIN+"workspace.html")
    page.wait_for_function("typeof PrismWorkspace==='object'")
    page.evaluate("""()=>{deliver({type:'settings',snapshot:{theme:'Sky',textScale:130,commands:{}}});
      deliver({type:'page',page:'settings',section:'npu'});
      deliver({type:'npu-status',value:{available:true}});}""")
    capture=page.locator("#npu-capture")
    clear=page.locator("#npu-clear")
    copy=page.locator("#npu-copy")
    capture.click()
    clear.click()
    assert capture.is_disabled() and clear.is_disabled(), "retry enabled before the canceled child exits"
    assert page.locator("#npu-status").inner_text()=="正在取消…"
    assert page.evaluate("sent.filter(s=>s.action==='npu-clear').length")==1
    page.evaluate("deliver({type:'npu-result',text:'',busy:true,canceling:true,message:'正在取消…'})")
    assert capture.is_disabled() and clear.is_disabled()
    page.evaluate("deliver({type:'npu-result',text:'',busy:false,canceling:false,message:'已取消'})")
    assert capture.is_enabled() and copy.is_disabled() and clear.is_disabled()
    capture.click()
    page.evaluate("deliver({type:'npu-result',text:'合成识别结果',busy:false,message:'已识别'})")
    assert page.locator("#npu-result").input_value()=="合成识别结果" and copy.is_enabled()
    assert page.evaluate("sent.filter(s=>s.action==='npu-capture').length")==2
    clear.click()
    assert page.locator("#npu-result").input_value()=="" and capture.is_enabled()
    print("Actual workbench: cancel waits for worker, then valid retry and clear passed.",flush=True)
    page.close()


if __name__=="__main__":
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None)
        verify(browser)
        browser.close()
