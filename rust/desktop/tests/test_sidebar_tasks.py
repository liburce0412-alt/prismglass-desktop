"""Right-rail task contract with real Chromium DOM; Windows persistence tested separately."""
import json
import sys

from playwright.sync_api import sync_playwright

from test_bookmark_edit import ORIGIN, route_sidebar


def check(browser, scale):
    page = browser.new_page(viewport={"width": 680, "height": 880}, device_scale_factor=scale)
    page.set_default_timeout(4000)
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.route("**/*", route_sidebar)
    page.add_init_script("""
       window.chrome ??= {}; chrome.webview = new EventTarget();
       window.sent=[];
       chrome.webview.postMessage=value=>{try{sent.push(JSON.parse(value));}catch{}};
       window.deliver=data=>chrome.webview.dispatchEvent(new MessageEvent('message',{data}));
    """)
    page.goto(ORIGIN + "shelf.html")
    def send(data):
        page.evaluate("data=>deliver(data)", data)
    def action(name):
        return page.evaluate("name=>sent.filter(x=>x.action===name).at(-1)", name)
    send({"type":"layout","scale":1,"theme":"Sky","paused":True})
    send({"type":"expanded","mode":"tasks","value":True,"pinned":True})
    rows = [
        {"id":"0","text":"同名","done":True},
        {"id":"1","text":"同名","done":False},
    ]
    def snapshot(tasks, revision=None):
        state={"tasks":tasks,"links":[],"countdownTitle":"","countdownDate":""}
        if revision is not None:
            state["taskRevision"]=revision
        send({"type":"local-state","state":state})
    snapshot(rows)
    assert page.get_by_role("button", name="删除：同名").count()==0, "release does not accept remove"
    page.get_by_role("button", name="完成：同名", exact=True).click()
    assert action("task-toggle")=={"action":"task-toggle","value":"1"}, "release keeps original protocol"
    snapshot(rows, 7)
    field = page.get_by_role("textbox", name="新事项")
    field.fill("保留的草稿")
    field.press("Enter")
    assert field.input_value()=="保留的草稿", "adding clears text before host acknowledgement"
    assert page.get_by_role("button", name="添加", exact=True).is_disabled()
    send({"type":"error","action":"task-add","message":"模拟磁盘写入失败"})
    assert field.input_value()=="保留的草稿" and page.get_by_text("模拟磁盘写入失败").is_visible()
    field.press("Enter")
    send({"type":"saved","scope":"tasks","action":"task-add","message":"已保存"})
    assert field.input_value()==""
    field.fill("已提交")
    field.press("Enter")
    field.fill("未提交的新草稿")
    send({"type":"saved","scope":"tasks","action":"task-add","message":"已保存"})
    assert field.input_value()=="未提交的新草稿"
    page.get_by_role("button", name="完成：同名", exact=True).click()
    expected = {"value":"1","revision":7,"previousText":"同名","previousDone":False}
    assert action("task-toggle")==dict(expected, action="task-toggle")
    page.get_by_role("button", name="删除：同名").nth(1).click()
    assert action("task-remove")==dict(expected, action="task-remove")
    assert page.get_by_role("button", name="删除：同名").count()==2, "do not assume write success"
    send({"type":"error","action":"task-remove","message":"待办已更新"})
    assert page.get_by_role("button", name="删除：同名").count()==2, "failure must retain row"
    page.get_by_role("button", name="删除：同名").nth(1).click()
    send({"type":"saved","scope":"tasks","action":"task-remove","message":"已保存"})
    snapshot(rows[:1], 8)
    send({"type":"expanded","mode":"tasks","value":False})
    send({"type":"expanded","mode":"tasks","value":True,"pinned":True})
    snapshot(rows[:1], 8)
    assert page.get_by_role("button", name="删除：同名").count()==1
    assert page.get_by_role("button", name="标记未完成：同名").is_visible()
    assert not errors, errors
    page.close()
    return {"dpr": scale,"checks":["legacy protocol","add waits for save","failure keeps draft",
        "success clears matching draft only","newer draft kept","toggle sends identity and revision",
        "delete sends identity and revision","failed delete retains row","refresh and reopen keep remaining row"]}


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None)
        print(json.dumps([check(browser,s) for s in (1,1.5)], ensure_ascii=False, indent=2))
        browser.close()
