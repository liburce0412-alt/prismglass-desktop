"""Offline WebView DOM/input regression. Requires Playwright + Chromium, not Win32.
Run: python rust/desktop/tests/test_workspace_lamps.py [path-to-chromium]
"""
import mimetypes
import sys
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[3]
WEB = ROOT / "src/LiquidDesktop"
SHELL = ROOT / "rust/desktop/src/workspace"
ORIGIN = "https://workspace.invalid/"
ASSETS = set((SHELL / "assets.txt").read_text().splitlines())


def resource(route):
    url = route.request.url
    if not url.startswith(ORIGIN):
        return route.abort()
    name = urlsplit(url).path[1:]
    if name == "workspace.html":
        body = (WEB / name).read_text().replace('<link rel="stylesheet" href="workspace.css">', '').replace('</head>', '<link rel="stylesheet" href="desktop-shell.css"></head>')
    elif name == "glass-editor.html":
        body = (WEB / name).read_text().replace('</head>', '<link rel="stylesheet" href="desktop-editor.css"></head>')
    elif name == "workspace.js":
        body = "\n".join(f.read_text() for f in [SHELL / "desktop-shell.js", SHELL / "extension.js", WEB / name])
    elif name == "flight.svg":
        body = (SHELL / name).read_bytes()
    elif name in {"desktop-shell.css", "desktop-editor.css"}:
        body = "\n".join(f.read_text() for f in [SHELL.parent / "material.css", SHELL / "desktop-controls.css", SHELL / name])
    elif name in ASSETS and (WEB / name).is_file():
        body = (WEB / name).read_bytes()
    elif name == "brand.png":
        body = (ROOT / "assets/Brand/prismglass-icon-refined-256.png").read_bytes()
    else:
        return route.fulfill(status=404)
    return route.fulfill(body=body, content_type=mimetypes.guess_type(name)[0] or "application/octet-stream")


def verify(browser, scale):
    page = browser.new_page(device_scale_factor=scale, viewport={"width": 1000, "height": 720})
    page.route("**/*", resource)
    page.add_init_script("""window.chrome ??= {}; window.chrome.webview = new EventTarget();
        window.actions=[]; window.chrome.webview.postMessage = s => { try {
          const o=JSON.parse(s); if(o.action==='close'||o.action==='window') actions.push(o.command||o.action);
        } catch {} };""")
    page.goto(ORIGIN + "workspace.html")
    geometry = page.evaluate("PrismDesktop.geometry()")
    assert (geometry["width"], geometry["height"], geometry["materialScale"]) == (1000*scale, 720*scale, scale)
    red = page.locator('[data-window=close]')
    red.wait_for()
    r = red.bounding_box()
    x, y = r["x"]+r["width"]/2, r["y"]+r["height"]/2
    lamps = page.locator('[data-window]')
    assert lamps.count() == 3
    assert red.evaluate("e=>getComputedStyle(e,'::before').width") == "14px"
    assert lamps.nth(1).bounding_box()["x"] - r["x"] == 23
    red.evaluate("el=>el.addEventListener('pointerdown',e=>window.lastPointer=e.pointerId)")
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.move(x+150, y+65)
    page.mouse.move(x, y)
    page.mouse.up()
    assert page.evaluate("actions") == [], "dragging out and back dispatched close"
    for event in ["blur", "lostpointercapture", "host-inactive"]:
        page.mouse.down()
        if event == "blur":
            page.evaluate("window.dispatchEvent(new Event('blur'))")
        elif event == "host-inactive":
            page.evaluate("chrome.webview.dispatchEvent(new MessageEvent('message',{data:{type:'active',active:false}}))")
        else:
            red.evaluate("el=>{if(el.hasPointerCapture(lastPointer))el.releasePointerCapture(lastPointer)}")
        page.mouse.up()
        assert page.evaluate("actions") == [], f"{event} failed to cancel the press"
        page.evaluate("chrome.webview.dispatchEvent(new MessageEvent('message',{data:{type:'active',active:true}}))")
    red.click()
    page.locator('[data-window=minimize]').press("Enter")
    page.locator('[data-window=zoom]').press("Space")
    assert page.evaluate("actions") == ["close","minimize","zoom"]
    print(f"{scale:g}x: out/back, blur, lost capture, host deactivation, click, Enter and Space passed")
    page.close()


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None, headless=True)
        for scale in [1, 1.5]:
            verify(browser, scale)
        browser.close()
