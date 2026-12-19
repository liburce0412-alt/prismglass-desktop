"""P07/P14: same offline Chromium inputs on 2.0.1 and candidate workbench assets.
No system application index, picker, file contents, companion, or OS launcher is used.
The synthetic host owns snapshots and acknowledges requests; its answers are not native proof.
"""
import argparse
import json
import re

from playwright.sync_api import expect, sync_playwright

from test_workspace_lamps import ORIGIN, resource
from test_workspace_matrix import REFERENCE, reference_resource


def run(browser, reference, width, height, dpr, text_scale):
    context = browser.new_context(viewport={"width": width, "height": height},
                                  device_scale_factor=dpr, reduced_motion="reduce",
                                  service_workers="block")
    page = context.new_page()
    page.set_default_timeout(12000)
    errors, unexpected, checked = [], [], []
    page.on("pageerror", lambda error: errors.append(str(error)))

    def local(route):
        if not route.request.url.startswith(ORIGIN):
            unexpected.append(route.request.url)
            return route.abort()
        return (reference_resource if reference else resource)(route)

    context.route("**/*", local)
    page.add_init_script("""window.chrome ??= {}; window.chrome.webview=new EventTarget();
        window.trace=[]; chrome.webview.postMessage=m=>{if(typeof m==='string'&&m[0]==='{')trace.push(JSON.parse(m))};""")

    def host(message):
        page.evaluate("(m)=>chrome.webview.dispatchEvent(new MessageEvent('message',{data:m}))", message)

    def events(action):
        return page.evaluate("a=>trace.filter(x=>x.action===a)", action)

    def catalog_actions():
        return [(m["command"], m["revision"]) for m in events("apps")]

    def section(key):
        page.locator(f"#settings-nav [data-page='{key}']").click()
        expect(page.locator("#settings-fields")).to_have_attribute("data-section", key)

    def check(name, observed):
        assert observed, (name, reference, width, dpr)
        checked.append(name)

    def single_request(label, command, rev):
        before = catalog_actions()
        page.locator(".apps-add").click()
        page.get_by_role("button", name=label, exact=True).click()
        check(f"request:{command}", catalog_actions() == before + [(command, rev)])

    cfg = dict(gridColumns=6, showLabels=True, textScale=text_scale, glassOpacity=100,
               liveGlassBackground=False, reducedMotion=True, trafficLights="left", theme="Sky",
               stageManager=False, monitors=[], desktopWidgets=[], photoCards=[],
               hotkey="Ctrl+Alt+Space", commands={}, photoBusy=False, revision=21)
    def availability(available):
        host({"type": "settings", "snapshot": dict(cfg, companionAvailable=available)})

    page.goto(ORIGIN + "workspace.html")
    page.wait_for_function("typeof PrismWorkspace!=='undefined' && typeof PrismApps!=='undefined'")
    availability(False)
    host({"type": "page", "page": "settings", "section": "welcome"})
    section("companion")
    manage = page.locator("#companion-open")
    if reference:
        # The reference bundles its companion. The Rust build instead exposes an optional add-on.
        expect(manage).to_be_enabled()
        check("bundled-reference desktop entrance", not events("companion-open"))
    else:
        expect(manage).to_be_disabled()
        expect(page.locator("#settings-fields")).to_contain_text("伴随屏由独立应用提供")
        manage.evaluate("e=>e.click()")
        check("missing companion cannot post an open", not events("companion-open"))
        section("welcome")
        entry = page.locator("button[data-target='companion']")
        expect(entry).to_be_disabled()
        expect(entry).to_contain_text("未安装")
        entry.evaluate("e=>e.click()")
        check("welcome missing companion also blocks open", not events("companion-open"))
        section("companion")
    availability(True)
    expect(manage).to_be_enabled()
    before = events("companion-open")
    manage.click()
    check("available companion delegates once", events("companion-open") == before + [{"action": "companion-open"}])
    host({"type": "error", "message": "测试伴随屏启动失败"})
    expect(page.locator("#workspace-status")).to_have_text("测试伴随屏启动失败")
    check("launch error stays on companion page", page.locator("#settings-fields").get_attribute("data-section") == "companion")
    if not reference:
        if width < 600:
            page.keyboard.press("Alt+ArrowLeft")
        else:
            page.locator("#section-back").click()
        expect(page.locator("#settings-fields")).to_have_attribute("data-section", "welcome")
        if width < 600:
            page.keyboard.press("Alt+ArrowRight")
        else:
            page.locator("#section-forward").click()
        expect(page.locator("#settings-fields")).to_have_attribute("data-section", "companion")
        check("back/forward has no launch side effect", events("companion-open") == before + [{"action": "companion-open"}])
    section("welcome")
    welcome = page.locator("#settings-fields button").filter(has_text="连接 iPad") if reference else page.locator("button[data-target='companion']")
    welcome.click()
    check("welcome delegates once when available", len(events("companion-open")) == len(before) + 2)
    section("launcher")
    expect(page.locator("#settings-fields")).to_contain_text("开始菜单")
    expect(page.locator("#settings-fields")).to_contain_text("手动添加")
    grid = page.locator('[data-setting="gridColumns"]')
    labels = page.locator('[data-setting="showLabels"]')
    grid.select_option("5")
    page.wait_for_function("trace.some(m=>m.action==='settings'&&m.changes.gridColumns===5)")
    save=events("settings")[-1]
    cfg.update(gridColumns=5, revision=22)
    host({"type":"saved", "scope":"settings", "message":"已保存", "request":save.get("request")})
    availability(True)
    labels.uncheck()
    page.wait_for_function("trace.some(m=>m.action==='settings'&&m.changes.showLabels===false)")
    save=events("settings")[-1]
    cfg.update(showLabels=False, revision=23)
    host({"type":"saved", "scope":"settings", "message":"已保存", "request":save.get("request")})
    availability(True)
    check("grid and label edits sent to settings, not catalog",
          [m["changes"] for m in events("settings")]==[{"gridColumns":5},{"showLabels":False}])
    page.locator("#settings-fields button").filter(has_text="整理应用与分类").click()
    apps_page = page.locator("#apps-page")
    expect(apps_page).to_be_visible()
    # configure() runs while the catalog is hidden. Its ResizeObserver
    # publishes the configured column count once the visible grid is laid out.
    expect(apps_page.locator(".apps-grid")).to_have_css("--apps-columns", "5")
    expect(apps_page).to_have_class(re.compile(r"(?:^|\s)apps-hide-labels(?:\s|$)"))
    checked.append("catalog uses saved grid and labels")
    cats = [{"id":"apps","name":"应用","order":0}, {"id":"docs","name":"文档","order":1}]
    def item(id_, name, kind, cat, order, path):
        return dict(id=id_, name=name, kind=kind, category=cat, order=order, path=path, exists=True)
    entries = [item("start","样例工具","app","apps",0,r"X:\合成开始菜单\工具.lnk"),
               item("desktop","样例工具","app","apps",1,r"X:\合成桌面\工具.lnk"),
               item("store","样例商店","app","apps",2,"fixture:store"),
               item("note","手动文稿","file","docs",3,r"X:\合成目录\文稿.txt")]
    def snapshot(rev):
        host({"type":"apps","snapshot":{"entries":entries,"folders":[],"categories":cats,"revision":rev}})
    snapshot(41)
    tiles = page.locator(".apps-tile")
    expect(tiles).to_have_count(4)
    check("duplicate names disambiguated by distinct source paths",
          [page.locator(f'[data-app-id="{i}"] .apps-detail').inner_text() for i in ("start","desktop")] ==
          [e["path"] for e in entries[:2]])
    page.locator(".apps-tabs").get_by_role("button", name="文档", exact=True).click()
    expect(tiles).to_have_count(1)
    check("category filter selects only file", tiles.first.get_attribute("data-app-id") == "note")
    before = catalog_actions()
    page.locator(".apps-add").click()
    page.get_by_role("button", name="取消", exact=True).click()
    check("cancel add leaves snapshot and sends no request", catalog_actions()==before and tiles.count()==1)
    single_request("文件夹…", "pickFolder", 41)
    check("no host import result means catalog unchanged", tiles.count()==1)
    single_request("应用或文件…", "pick", 41)
    entries.append(item("import","第二份手动文稿","file","docs",4,r"X:\合成目录\新文稿.txt"))
    snapshot(42)
    expect(tiles).to_have_count(2)
    check("new snapshot preserves category and inserts exact imported ID",
          tiles.evaluate_all("es=>es.map(e=>e.dataset.appId)")==["note","import"])
    single_request("刷新已安装应用", "refresh", 42)
    host({"type":"apps-loading","loading":True})
    feedback = page.locator("#apps-feedback")
    expect(feedback).to_have_attribute("aria-busy","true")
    expect(feedback).to_contain_text("正在更新")
    host({"type":"apps-loading","loading":False})
    host({"type":"error","scope":"apps","message":"应用库扫描失败，请刷新"})
    expect(feedback).to_have_attribute("aria-busy","false")
    expect(feedback).to_have_text("应用库扫描失败，请刷新")
    check("refresh failure preserves previous visible items", tiles.count()==2)
    single_request("刷新已安装应用", "refresh", 42)
    host({"type":"apps-loading","loading":True})
    host({"type":"apps-loading","loading":False})
    snapshot(43)
    host({"type":"saved","scope":"apps","message":""})
    expect(feedback).to_have_text("")
    # The older dialog still describes revision 44, even if the host publishes
    # another scan before the user acts. Never let stale controls borrow 45.
    entries[-1]["exists"] = False
    snapshot(44)
    missing = page.locator('[data-app-id="import"]')
    missing.click()
    panel = page.get_by_role("dialog", name="第二份手动文稿")
    expect(panel).to_be_visible()
    entries[-1]["exists"] = True
    snapshot(45)
    panel.get_by_role("button", name="重新定位入口…", exact=True).click()
    command = events("apps")[-1]
    check("reference stale repair borrows newer revision" if reference else "stale repair keeps revision that user saw",
          command["command"]=="repair" and command["id"]=="import"
          and command["revision"] == (45 if reference else 44))
    host({"type":"error","scope":"apps","message":"应用库已更新，请重试"})
    expect(feedback).to_have_text("应用库已更新，请重试")
    expect(missing).not_to_have_class(re.compile(r"\bunavailable\b"))
    # It is now a live entry. Use context menu (not launch) to verify fresh data.
    missing.click(button="right")
    panel.get_by_role("button", name="编辑搜索别名", exact=True).click()
    name = page.locator(".apps-name-input")
    name.fill("生成的别名")
    page.get_by_role("button", name="保存", exact=True).click()
    command = events("apps")[-1]
    check("reopened dialog delegates edit at refreshed revision",
          command["command"]=="alias" and command["id"]=="import" and command["name"]=="生成的别名" and command["revision"]==45)
    page.locator("#show-settings").click()
    expect(page.locator("#settings-fields")).to_have_attribute("data-section","launcher")
    check("return shows acknowledged display values", grid.input_value()=="5" and not labels.is_checked())
    check("no shell activation or accelerator requests",
          not any(m.get("command") in ("open","reveal","pin") for m in events("apps")))
    check("no page errors or external requests", not errors and not unexpected)
    context.close()
    return dict(source=REFERENCE if reference else "candidate", viewport=[width,height], dpr=dpr,
                textScale=text_scale, checks=checked)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("chromium", nargs="?")
    options = args.parse_args()
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=options.chromium)
        for width,height,dpr,text in [(560,420,1.5,130), (1000,720,1,100)]:
            for reference in (True,False):
                print(json.dumps(run(browser,reference,width,height,dpr,text),ensure_ascii=False),flush=True)
        browser.close()
