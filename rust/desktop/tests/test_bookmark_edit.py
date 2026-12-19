"""Real sidebar HTML/JS/CSS with a synthetic WebView host, offline and no site launches."""
import json
import sys
from playwright.sync_api import sync_playwright
from test_workspace_lamps import ORIGIN, ROOT, resource

NATIVE = ROOT / "rust/desktop/src"
WEB = ROOT / "src/LiquidDesktop"


def route_sidebar(route):
    name = route.request.url.removeprefix(ORIGIN)
    if name == "shelf.html":
        source = (WEB / name).read_text().replace(
            "</head>", '<link rel="stylesheet" href="sidebar-web.css"></head>'
        )
        return route.fulfill(body=source, content_type="text/html")
    if name == "glass-renderer.js":
        return route.fulfill(
            body=(NATIVE / "sidebar_web.js").read_text(), content_type="application/javascript"
        )
    if name == "sidebar-web.css":
        return route.fulfill(
            body="\n".join((NATIVE / path).read_text() for path in ("material.css", "sidebar_web.css")),
            content_type="text/css",
        )
    return resource(route)


def check(browser, scale):
    page = browser.new_page(viewport={"width": 680, "height": 880}, device_scale_factor=scale)
    page.set_default_timeout(4000)
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.route("**/*", route_sidebar)
    page.add_init_script("""
        window.chrome ??= {}; window.chrome.webview=new EventTarget();
        window.sent=[];
        chrome.webview.postMessage=value=>{try{sent.push(JSON.parse(value));}catch{}};
        window.deliver=data=>chrome.webview.dispatchEvent(new MessageEvent('message',{data}));
    """)
    page.goto(ORIGIN + "shelf.html")
    page.evaluate("""()=>{
       deliver({type:'layout',scale:1,theme:'Sky',paused:true});
       deliver({type:'expanded',mode:'links',value:true,pinned:true});
    }""")
    rows = [
        {"id": "0", "name": "同名", "url": "https://example.invalid/first"},
        {"id": "1", "name": "同名", "url": "https://example.invalid/second"},
    ]
    send = lambda payload: page.evaluate("data=>deliver(data)", payload)
    snapshot = lambda links, feature: send({
        "type": "local-state",
        "state": {"links": links, "linkEdit": feature, "tasks": [], "countdownTitle": "",
                  "countdownDate": ""},
    })
    snapshot(rows, False)
    assert page.get_by_role("button", name="编辑 同名").count() == 0, "legacy compatibility"
    snapshot(rows, True)
    name, url = page.locator("#link-name"), page.locator("#link-url")
    edit = page.get_by_role("button", name="编辑 同名")
    assert edit.count() == 2
    edit.nth(1).click()
    assert name.input_value() == "同名" and url.input_value() == rows[1]["url"]
    name.fill("不保存")
    page.get_by_role("button", name="取消编辑").click()
    assert name.input_value() == "" and url.input_value() == ""
    assert page.evaluate("sent.filter(x=>x.action==='link-edit').length") == 0
    edit.nth(1).click()
    name.fill("新名称")
    url.fill("https://example.invalid/updated")
    save = page.get_by_role("button", name="保存修改")
    page.locator("#links-page").evaluate("el=>el.querySelector('form').requestSubmit()")
    assert save.is_disabled() and name.is_disabled()
    command = page.evaluate("sent.find(x=>x.action==='link-edit')")
    assert command == {"action": "link-edit", "value": "1", "previousName": "同名",
                       "previousUrl": rows[1]["url"], "title": "新名称",
                       "url": "https://example.invalid/updated"}, command
    send({"type":"error","action":"link-edit","message":"本地模拟保存失败"})
    assert save.is_enabled() and name.input_value() == "新名称"
    assert url.input_value() == "https://example.invalid/updated"
    save.click()
    send({"type":"saved","action":"link-edit","scope":"links","message":"已保存"})
    snapshot([rows[0], {"id": "1", "name": "新名称", "url": "https://example.invalid/updated"}], True)
    assert name.input_value() == "" and page.locator("#link-cancel").is_hidden()
    page.get_by_role("button", name="移除 新名称").click()
    assert page.evaluate("sent.find(x=>x.action==='link-remove').value") == "1"
    assert not errors, errors
    page.close()
    return {"dpr": scale, "passed": ["legacy capability gate", "same-name selection", "cancel",
                                    "save payload", "failed save retains draft", "retry and update",
                                    "remove edited link"]}


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if len(sys.argv) > 1 else None)
        result = [check(browser, scale) for scale in (1, 1.5)]
        print(json.dumps(result, indent=2))
