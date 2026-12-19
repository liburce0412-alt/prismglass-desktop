"""Isolated Chromium contract test using the real settings page and a second writer.
Run: python -B rust/desktop/tests/test_settings_revision.py [chromium]
"""
import sys

from playwright.sync_api import sync_playwright

from test_workspace_lamps import ORIGIN, resource


def verify(browser, negotiated):
    page = browser.new_page(viewport={"width": 1000, "height": 750})
    page.route("**/*", resource)
    page.add_init_script("""window.chrome ??= {}; window.chrome.webview = new EventTarget();
        window.patches=[];
        window.chrome.webview.postMessage=raw=>{try{const m=JSON.parse(raw);if(m.action==='settings')patches.push(m);}catch{}};""")
    page.goto(ORIGIN + "workspace.html")

    initial = {"revision": 21, "reducedMotion": False, "theme": "Sky",
               "textScale": 100, "trafficLights": "left"}
    if negotiated:
        initial["settingsProtocol"] = 1
    page.evaluate("""snapshot=>{PrismWorkspace.receive({type:'settings',snapshot});
         PrismWorkspace.receive({type:'page',page:'settings',section:'appearance'});}""", initial)

    def snapshot(revision, **changes):
        value = {**initial, "revision": revision, **changes}
        page.evaluate("snapshot=>PrismWorkspace.receive({type:'settings',snapshot})", value)
        return value

    def receive(kind, **fields):
        page.evaluate("message=>PrismWorkspace.receive(message)", {"type":kind, "scope":"settings", **fields})

    def patch(index):
        page.wait_for_function("index=>patches.length>index", arg=index, polling=30)
        return page.evaluate("index=>patches[index]", index)

    # Change a visible control, then a distinct writer publishes a newer snapshot
    # in the same task before the debounce can send our draft.
    page.evaluate("""()=>{document.querySelector('[data-setting=reducedMotion]').click();
        const snapshot={...PrismWorkspace.state.settings,revision:22,reducedMotion:false,theme:'Astro'};
        PrismWorkspace.receive({type:'settings',snapshot});}""")
    first = patch(0)
    assert first["changes"] == {"reducedMotion": True}, first
    if not negotiated:
        assert first["revision"] == 22 and "settingsRequest" not in first, first
        receive("saved")
        assert page.locator("#discard-settings").is_hidden()
        print("Legacy-shaped host still uses its existing protocol and unscoped revision acknowledgement")
        page.close()
        return

    assert first["revision"] == 21, f"queued draft adopted another writer's revision: {first}"
    request = first["settingsRequest"]
    receive("saved", settingsRequest=request + 100, revision=22)
    assert page.evaluate("PrismWorkspace.state.sent") == {"reducedMotion": True}
    receive("error", settingsRequest=request, revision=22, conflict=True, message="模拟：设置已在其他入口更新")
    assert page.locator("[data-setting=reducedMotion]").is_checked()
    assert page.locator("#retry-save").inner_text() == "确认按当前版本保存"
    assert page.locator("#discard-settings").is_visible()
    # Editing a blocked draft must not silently rebase or save it.
    page.evaluate("()=>{PrismWorkspace.change('textScale',115);PrismWorkspace.sendPatch();}")
    assert page.evaluate("patches.length") == 1
    page.locator("#retry-save").click()
    retry = patch(1)
    assert retry["settingsRequest"] != request and retry["revision"] == 22
    assert retry["changes"] == {"reducedMotion": True,"textScale": 115}
    page.evaluate("()=>PrismWorkspace.change('trafficLights','right')")
    snapshot(23, reducedMotion=True, textScale=115, theme="Astro")
    receive("saved", settingsRequest=retry["settingsRequest"], revision=23)
    queued = patch(2)
    assert queued["revision"] == 23 and queued["changes"] == {"trafficLights":"right"}, queued
    snapshot(24, reducedMotion=True, textScale=115, theme="Astro", trafficLights="right")
    receive("saved", settingsRequest=queued["settingsRequest"], revision=24)
    assert page.evaluate("PrismWorkspace.state.settings.theme") == "Astro"
    assert page.locator("#retry-save").is_hidden()

    # Same-field stale snapshot, a duplicate old result, and discard rather than
    # overwriting the newer state.
    page.evaluate("()=>{PrismWorkspace.change('textScale',110);PrismWorkspace.sendPatch();}")
    outgoing = patch(3)
    snapshot(25, reducedMotion=True, textScale=125, theme="Astro", trafficLights="right")
    receive("error", settingsRequest=queued["settingsRequest"], revision=24, conflict=True)
    assert page.evaluate("PrismWorkspace.state.sent") == {"textScale": 110}
    receive("error", settingsRequest=outgoing["settingsRequest"], revision=25, conflict=True)
    assert page.evaluate("PrismWorkspace.state.settings.textScale") == 110
    page.locator("#discard-settings").click()
    assert page.evaluate("PrismWorkspace.state.settings.textScale") == 125
    assert page.evaluate("PrismWorkspace.state.pending") == {}
    assert page.locator("#retry-save").is_hidden()
    # Older broadcasts must not move the workbench back.
    snapshot(24, textScale=110)
    assert page.evaluate("PrismWorkspace.state.settings.revision") == 25

    # Storage errors retain the exact draft without claim of save.
    page.evaluate("()=>{PrismWorkspace.change('textScale',105);PrismWorkspace.sendPatch();}")
    outgoing = patch(4)
    receive("error", settingsRequest=outgoing["settingsRequest"], revision=25, message="模拟写入失败")
    assert page.locator("#retry-save").inner_text() == "重试保存"
    assert page.evaluate("PrismWorkspace.state.pending") == {"textScale": 105}
    page.locator("#retry-save").click()
    retry = patch(5)
    assert retry["revision"] == 25 and retry["changes"] == {"textScale": 105}
    print("Negotiated settings: stale queued revision, matched ACK, retained/edited drafts, explicit retry/discard, chained acknowledgement, and recoverable write failure")
    snapshot(26, textScale=105)
    receive("saved", settingsRequest=retry["settingsRequest"], revision=26)

    # An offline-monitor choice retains its per-field precondition after the
    # workbench revision changes. Explicitly reviewed retry updates that condition.
    offline = {"id":"offline1", "name":"离线夹具", "connected":False, "editable":True,
               "enabled":True, "top":True, "left":True, "right":True, "dock":True,
               "dockEdge":"bottom", "dockOffset":20}
    snapshot(27, monitors=[offline])
    page.evaluate("PrismWorkspace.receive({type:'page',page:'settings',section:'displays'})")
    offset = page.locator(".monitor-card input[type=range]")
    offset.evaluate("el=>{el.value='40';el.dispatchEvent(new Event('change',{bubbles:true}));}")
    outgoing = patch(6)
    assert outgoing["revision"] == 27
    assert outgoing["changes"]["monitors"][0]["edits"] == {"dockOffset":{"from":20,"to":40}}
    snapshot(28, monitors=[{**offline, "dockOffset":56, "dock":False}])
    receive("error", settingsRequest=outgoing["settingsRequest"], revision=28, conflict=True)
    assert offset.input_value() == "40"
    assert not page.get_by_role("checkbox", name="Dock", exact=True).is_checked()
    page.locator("#retry-save").click()
    reviewed = patch(7)
    assert reviewed["revision"] == 28
    assert reviewed["changes"]["monitors"] == [{"id":"offline1","edits":{"dockOffset":{"from":56,"to":40}}}]
    print("Negotiated stale display offset: retained only the edited field, preserved the other writer's Dock choice, and retried against the reviewed prior value")
    page.close()


if __name__ == "__main__":
    with sync_playwright() as pw:
        chromium = pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None, headless=True)
        verify(chromium, False)
        verify(chromium, True)
        chromium.close()
