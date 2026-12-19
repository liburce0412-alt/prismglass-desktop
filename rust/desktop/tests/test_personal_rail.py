"""Actual right-rail DOM at two DPRs, with an offline synthetic WebView host."""

import json
import subprocess
import sys
from datetime import datetime, timezone

from playwright.sync_api import sync_playwright

from test_bookmark_edit import ORIGIN, ROOT, route_sidebar


FIVE = ("notes", "tasks", "countdown", "links", "calculator")


def check(browser, scale, reference=None):
    page = browser.new_page(
        viewport={"width": 680, "height": 880},
        device_scale_factor=scale,
        timezone_id="Asia/Shanghai",
        reduced_motion="reduce",
    )
    page.set_default_timeout(4000)
    page.clock.set_fixed_time(datetime(2026, 12, 20, 4, tzinfo=timezone.utc))
    errors, passed = [], []
    page.on("pageerror", lambda error: errors.append(str(error)))

    def route(request):
        if reference is not None and request.request.url == ORIGIN + "shelf.js":
            return request.fulfill(body=reference, content_type="application/javascript")
        return route_sidebar(request)

    page.route("**/*", route)
    page.add_init_script("""
        window.chrome ??= {}; chrome.webview = new EventTarget();
        window.sent = [];
        chrome.webview.postMessage = value => {
          try { sent.push(JSON.parse(value)); } catch {}
        };
        window.deliver = data => chrome.webview.dispatchEvent(new MessageEvent('message',{data}));
    """)
    page.goto(ORIGIN + "shelf.html")

    def deliver(data):
        page.evaluate("data => deliver(data)", data)

    def open_mode(mode):
        tab = page.locator(f'#triggers [data-mode="{mode}"]')
        assert tab.is_hidden(), "Rust supplies the visible rail trigger outside the WebView"
        deliver({"type":"expanded", "mode":mode, "value":True, "pinned":True})
        assert tab.get_attribute("aria-expanded") == "true", mode
        assert page.locator(f"#{mode}-page").is_visible(), mode
        assert sum(page.locator(f"#{other}-page").is_visible() for other in FIVE) == 1

    def close():
        page.locator("#close").click()
        assert page.locator("#panel").get_attribute("aria-hidden") == "true"

    def snapshot(title="", date=""):
        deliver({"type":"local-state","state":{"tasks":[],"links":[],"countdownTitle":title,
                                                "countdownDate":date}})

    def last_action(name):
        return page.evaluate("name => sent.filter(x => x.action === name).at(-1)", name)

    deliver({"type":"layout","scale":1,"theme":"Sky","paused":True})
    snapshot()
    for mode in FIVE:
        open_mode(mode)
        close()
    passed.append("five native-entry messages open only their own WebView panel and close")

    open_mode("countdown")
    title = page.locator("#countdown-title")
    date = page.locator("#countdown-date")
    save = page.get_by_role("button", name="保存倒计时")
    hero = lambda: tuple(page.locator("#countdown-" + part).inner_text()
                         for part in ("name", "days", "label"))
    empty = ("尚未设置倒计时", "—", "设置下方的名称和日期")
    assert hero() == empty
    snapshot("过去的交付", "2026-12-19")
    assert hero() == ("过去的交付", "1", "天前已到来")
    snapshot("今日交付", "2026-12-20")
    assert hero() == ("今日交付", "0", "就是今天")
    title.fill("下一次交付")
    date.fill("2026-12-22")
    save.click()
    assert last_action("countdown-save") == {
        "action":"countdown-save","value":"下一次交付","date":"2026-12-22"}
    assert hero() == ("今日交付", "0", "就是今天"), "unsaved draft must not appear as saved"
    deliver({"type":"error","action":"countdown-save","message":"合成保存失败"})
    assert page.get_by_text("合成保存失败").is_visible()
    assert title.input_value() == "下一次交付" and date.input_value() == "2026-12-22"
    save.click()
    deliver({"type":"saved","scope":"countdown","action":"countdown-save","message":"已保存"})
    snapshot("下一次交付", "2026-12-22")
    close()
    open_mode("countdown")
    assert hero() == ("下一次交付", "2", "天后到来")
    assert title.input_value() == "下一次交付" and date.input_value() == "2026-12-22"
    snapshot()  # The refresh transmitted after clearing via the companion native tool.
    assert not title.input_value() and not date.input_value()
    assert page.locator('#triggers [data-mode="countdown"] .rail-summary').text_content() == "设置日期"
    passed.append("date save payload, failure draft, retry, reopen, past/today/future, cleared summary")

    close()
    open_mode("calculator")
    field = page.locator("#calculator-input")
    result = page.locator("#calculator-result")
    for expression, hint in [("7÷0","不能除以零"),("(2+5","请补齐括号"),
                             ("1+z","只支持数字、括号和四则运算")]:
        field.fill(expression)
        field.press("Enter")
        assert result.inner_text() == hint and "invalid" in result.get_attribute("class")
    page.locator('[data-key="clear"]').click()
    assert field.input_value() == "" and result.inner_text() == "0"
    assert "invalid" not in (result.get_attribute("class") or "")
    field.fill("(-2.5+4)×3")
    field.press("Enter")
    assert result.inner_text() == "4.5"
    close()
    open_mode("calculator")
    assert field.input_value() == "(-2.5+4)×3" and result.inner_text() == "4.5", "same open WebView"
    assert last_action("calculator-save") is None, "WebView calculator does not claim disk persistence"
    passed.append("calculator invalid input, clear, recovery, close/reopen in same WebView")

    # Keep the stale-body assertion after calculator so a baseline failure
    # still proves the two tools were actually reached and exercised.
    close()
    open_mode("countdown")
    current = hero()
    if reference is None:
        assert current == empty, f"stale cleared countdown body: {current!r}"
        passed.append("cleared native date resets the expanded body")
    else:
        assert current == ("下一次交付","2","天后到来"), "pinned release stale-body negative control"
        passed.append("pinned 2.0.1 reproduced stale cleared body")
    assert not errors, errors
    page.close()
    return {"dpr":scale,"checks":passed}


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if len(sys.argv) > 1 else None)
        candidate = [check(browser, dpr) for dpr in (1,1.5)]
        evidence = {"candidate":candidate}
        if "--original" in sys.argv[2:]:
            original = subprocess.run(
                ["git", "show", "a299711d7e63a6f1386369b953f775635053fead:src/LiquidDesktop/shelf.js"],
                cwd=ROOT, check=True, capture_output=True, text=True,
            ).stdout
            evidence["pinned_reference"] = [check(browser, dpr, original) for dpr in (1,1.5)]
        print(json.dumps(evidence, ensure_ascii=False, indent=2))
        browser.close()
