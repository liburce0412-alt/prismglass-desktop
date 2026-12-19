"""Actual workbench page, synthetic release/status, no network or updater processes."""
import json
import sys
from playwright.sync_api import sync_playwright
from test_workspace_lamps import resource, ORIGIN


def run(browser, dpr):
    page = browser.new_page(device_scale_factor=dpr, viewport={"width": 910, "height": 680})
    page.route("**/*", resource)
    page.add_init_script("""window.chrome ??= {}; window.chrome.webview = new EventTarget();
        window.__posts=[]; chrome.webview.postMessage=x=>__posts.push(x);""")
    page.goto(ORIGIN + "workspace.html")
    page.wait_for_function("typeof PrismWorkspace !== 'undefined'")
    def event(data):
        page.evaluate("msg=>chrome.webview.dispatchEvent(new MessageEvent('message',{data:msg}))", data)
    event({"type":"settings","snapshot":{"gridColumns":6,"showLabels":True,"textScale":100,"glassOpacity":100,
          "monitors":[],"desktopWidgets":[],"photoCards":[],"commands":{},"theme":"Sky","reducedMotion":True,"trafficLights":"left"}})
    page.evaluate("PrismWorkspace.open('settings')")
    page.locator('#settings-nav [data-page="updates"]').click()
    def status(state, enabled, latest="", message=""):
        event({"type":"updates","value":{"current":"0.0.7","state":state,"automaticSupported":True,
              "automaticEnabled":enabled,"latest":latest,"message":message}})
    def sent():
        return page.evaluate("""()=>__posts.filter(s=>typeof s==='string'&&s.startsWith('{')).map(s=>JSON.parse(s))""")
    auto = page.locator("#updates-auto")
    status("idle", False)
    assert not auto.is_checked()
    page.locator("#updates-check").click()
    assert any(x.get("action") == "updates-check" for x in sent()) and not auto.is_checked()
    status("available", False, "0.0.8", "发现新版本，尚未暂存。")
    assert page.locator("#updates-latest").inner_text() == "0.0.8"
    assert "尚未暂存" in page.locator("#updates-status").inner_text() and not auto.is_checked()
    auto.click()
    assert any(x.get("action")=="updates-auto" and x["enabled"] is True for x in sent())
    status("checking", True, message="正在检查独立桌面更新…")
    assert auto.is_checked() and auto.is_enabled()  # user can still revoke while checking
    auto.click()
    assert any(x.get("action")=="updates-auto" and x["enabled"] is False for x in sent())
    status("installer-ready", False, "0.0.8", "已手动安装此版本，将在下次启动时试用；自动更新仍关闭。")
    assert not auto.is_checked() and "手动安装" in page.locator("#updates-status").inner_text()
    status("error", False, message="测试网络断开")
    assert page.locator("#updates-check").is_enabled() and "重试" in page.locator("#updates-check").inner_text()
    page.close()
    return {"dpr":dpr,"checks":["fresh-off","manual-check","availability-no-download","explicit-enable",
        "can-revoke-pending","manual-installer-stays-off","error-retry"]}

if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None)
        print(json.dumps([run(browser,dpr) for dpr in (1,1.5)], ensure_ascii=False))
        browser.close()
