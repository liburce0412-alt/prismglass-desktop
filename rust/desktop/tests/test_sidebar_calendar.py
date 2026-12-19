"""Offline real calendar HTML/JS, with only WebView host/layout messages simulated."""
import json
import sys
from playwright.sync_api import sync_playwright
from test_bookmark_edit import ORIGIN, WEB, route_sidebar


def calendar_resources(route):
    if route.request.url == ORIGIN + "sidedock.html":
        html = (WEB / "sidedock.html").read_text().replace(
            "</head>", '<link rel="stylesheet" href="sidebar-web.css"></head>'
        )
        return route.fulfill(body=html, content_type="text/html")
    return route_sidebar(route)


def run(browser, dpi):
    page = browser.new_page(
        viewport={"width": 840, "height": 680}, device_scale_factor=dpi
    )
    page.set_default_timeout(4000)
    errors = []
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.route("**/*", calendar_resources)
    page.add_init_script("""
      window.chrome ??= {}; window.chrome.webview = new EventTarget();
      window.sent = [];
      chrome.webview.postMessage = message => sent.push(message);
      window.deliver = data => chrome.webview.dispatchEvent(new MessageEvent("message",{data}));
      window.Date = class extends Date {
        constructor(...args) { super(...(args.length ? args : [2028,1,29,14,45,19])); }
        static now() { return new Date().getTime(); }
      };
    """)
    page.goto(ORIGIN + "sidedock.html")
    page.evaluate("""()=>deliver({type:'layout',scale:1,theme:'Sky',paused:true,width:1920,
        height:1080,wallpaper:1,x:-1920,y:0});""")
    page.evaluate("()=>deliver({type:'open',mode:'calendar'})")
    page.wait_for_function("""()=>sent.some(s=>typeof s==='string' && s.startsWith('content:') &&
        JSON.parse(s.slice(8)).mode==='calendar') """)
    calendar = page.locator("#calendar-page")
    status = page.locator("#status-pages")
    assert calendar.is_visible() and status.is_hidden()
    assert calendar.locator("#large-time").inner_text() == "14:45"
    assert calendar.locator("#full-calendar .today").inner_text() == "29"
    title = page.locator("#calendar-today")
    assert title.inner_text() == "2028 年 2 月"
    page.locator("#previous-month").click()
    assert title.inner_text() == "2028 年 1 月"
    page.locator("#next-month").click()
    page.locator("#next-month").click()
    assert title.inner_text() == "2028 年 3 月"
    title.click()
    assert title.inner_text() == "2028 年 2 月"
    page.evaluate("()=>deliver({type:'open',mode:'closed'})")
    page.wait_for_function("()=>document.querySelector('#detail').inert")
    page.evaluate("()=>deliver({type:'open',mode:'calendar'})")
    page.wait_for_function("()=>!document.querySelector('#detail').inert")
    assert calendar.is_visible() and not errors, errors
    page.close()
    return {"dpr": dpi, "passed": ["calendar content acknowledgement", "pinned local timestamp",
                                 "leap date", "previous/next/reset month", "close and reopen"]}


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if len(sys.argv) > 1 else None)
        print(json.dumps([run(browser, dpi) for dpi in (1,1.5)], indent=2))
