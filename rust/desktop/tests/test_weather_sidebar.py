"""Provider fixture -> capped Rust cache -> real sidebar HTML/JS, offline.

Run from a Rust checkout with cargo, Playwright and Chromium:
python -B rust/desktop/tests/test_weather_sidebar.py [path-to-chromium]
"""
import json
import subprocess
import sys

from playwright.sync_api import sync_playwright
from test_sidebar_calendar import ORIGIN, calendar_resources
from test_workspace_lamps import ROOT, resource
from test_workspace_matrix import reference_resource


def fixture():
    # The Rust unit test drives the real provider/cache and the same projection
    # as the Windows host. A renamed or missing test must not silently pass.
    run = subprocess.run(
        ["cargo", "test", "--locked", "--offline", "-p", "prismglass-weather", "--lib",
         "tests::sidebar_fixture_tracks_msn_outage_slot_and_distinct_place",
         "--", "--exact", "--nocapture"],
        cwd=ROOT, capture_output=True, text=True,
    )
    if run.returncode:
        raise RuntimeError(run.stdout + run.stderr)
    (line,) = [s.removeprefix("WEATHER_CARD_FIXTURE=") for s in run.stdout.splitlines()
               if s.startswith("WEATHER_CARD_FIXTURE=")]
    return json.loads(line)


def run(browser, rows, dpr, zone):
    page = browser.new_page(
        viewport={"width": 840, "height": 680}, device_scale_factor=dpr, timezone_id=zone,
    )
    errors = []
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.set_default_timeout(5000)
    page.route("**/*", calendar_resources)
    page.add_init_script("""
        window.chrome ??= {}; chrome.webview = new EventTarget();
        chrome.webview.postMessage = () => {};
        window.deliver = data => chrome.webview.dispatchEvent(new MessageEvent('message',{data}));
    """)
    page.goto(ORIGIN + "sidedock.html")
    page.evaluate("""()=>{deliver({type:'layout',scale:1,theme:'Sky',paused:true,width:1920,height:1080,
                       wallpaper:1,x:0,y:0});deliver({type:'open',mode:'weather'});}""")
    get = lambda id_: page.locator("#" + id_).text_content()
    def show(name):
        w = rows[name]
        page.evaluate("data=>deliver(data)", {"type":"widgets","weather":w,"sourceStatus":{"weather":{
            "available":w["ready"]}}, "music":{"title":"","artist":"","cover":"","playing":False}})
        return page.locator('[data-widget-page="weather"]').get_attribute("data-state")

    assert show("msn") == "ready"
    # Observation 19:42 Asia/Shanghai, downloaded 19:45; neither the
    # host computer's timezone nor time of download is the sample time.
    assert "19:42" in get("weather-stamp") and "19:45" not in get("weather-stamp"), get("weather-stamp")
    assert get("weather-source") == "微软天气 · 中国天气网 · 观测数据"
    assert "晴朗" == get("weather-condition") and get("weather-feels") == "体感 10°"
    assert get("sun-times") == "日出 06:46 · 日落 17:21"
    assert show("outage") == "stale"
    assert get("weather-stamp").startswith("上次天气") and "19:42" in get("weather-stamp")
    assert show("expired") == "unavailable"
    assert get("weather-status") == "缓存已过期" and get("weather-temp") == "—"
    assert get("weather-stamp") == "已过期 · 11-24 19:42 数据"
    assert show("other") == "unavailable"
    assert get("weather-stamp") == "等待有效数据"
    assert page.locator("#weather-source").is_hidden() and get("rail-weather") == "—"
    assert show("slot") == "ready"
    assert get("weather-source") == "7Timer! · NOAA GFS · 3 小时分时预报"
    assert get("weather-stamp") == "11-21 14:00 至 11-21 17:00", get("weather-stamp")
    assert get("sun-times") == "日出日落暂不可用"
    assert show("msn") == "ready" and get("weather-source").endswith("观测数据")
    assert not errors, errors
    page.close()
    return {"dpr":dpr, "deviceTimezone":zone,
            "states":["msn","cached after outage","expired","same name different coordinates",
                      "independent forecast slot","restored observation"]}


def city_search(browser, places, reference):
    # Actual shipped page and click handlers, with a deterministic host reply.
    page = browser.new_page(viewport={"width":667,"height":480},device_scale_factor=1.5)
    errors = []
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.route("**/*", reference_resource if reference else resource)
    page.set_default_timeout(5000)
    page.add_init_script("""
        window.chrome ??= {}; chrome.webview = new EventTarget(); window.sent = [];
        chrome.webview.postMessage = text => {try{sent.push(JSON.parse(text));}catch{}};
        window.deliver = data => chrome.webview.dispatchEvent(new MessageEvent('message',{data}));
    """)
    page.goto(ORIGIN + "workspace.html")
    page.wait_for_function("typeof PrismWorkspace==='object'")
    page.evaluate("""()=>{deliver({type:'settings',snapshot:{theme:'Sky',glassOpacity:100,
            trafficLights:'left',monitors:[],commands:{},revision:1}});
            deliver({type:'page',page:'settings',section:'weather'});}""")
    if not reference:
        page.get_by_text("天气来源与定位隐私", exact=True).click()
        assert "国内城市优先使用微软 MSN 天气" in page.locator("#settings-fields").inner_text(), (errors,page.locator("#settings-fields").inner_text())
    query = page.locator("#weather-query")
    query.fill("南昌")
    query.press("Enter")
    latest = lambda: page.evaluate("sent.at(-1)")
    first = latest()
    assert first["action"] == "weather-search" and first["query"] == "南昌",first
    def results(request, rows, more=False):
        page.evaluate("data=>deliver(data)", {"type":"weather-results","request":request,
                      "places":rows,"more":more})
    buttons = page.locator("#weather-results button")
    if reference:
        # 2.0.1 searches online directly; it does not have Rust's local-first
        # city list or the separate "other locations" action.
        assert page.locator("#weather-others").count() == 0
        pending = first
        page.locator("#weather-cancel").click()
        assert latest()["action"] == "weather-cancel"
        results(pending["request"], places)
        assert buttons.count() == 0
        query.press("Enter")
    else:
        results(first["request"], places[:1], True)
        page.locator("#weather-others").click()
        pending = latest()
        page.locator("#weather-cancel").click()
        assert latest() == {"action":"weather-cancel-others", "request":pending["request"]},latest()
        results(pending["request"], places)
        assert buttons.all_text_contents() == [places[0]["name"]], "late response after cancellation"
        page.locator("#weather-others").click()
    retry = latest()
    assert retry["request"] > pending["request"]
    results(retry["request"], places)
    assert buttons.all_text_contents() == [p["name"] for p in places]
    buttons.nth(1).click()
    assert latest() == {"action":"weather-select","request":retry["request"],"index":1}, latest()
    page.evaluate("place=>deliver({type:'weather-location',place})", places[1])
    assert places[1]["name"] in page.locator("#weather-current").inner_text()
    assert not errors,errors
    page.close()
    return {"settingsCity": "2.0.1" if reference else "Rust", "checked":[
        "direct search" if reference else "offline catalog", "cancel pending query", "late reply dropped", "same name disambiguation",
        "select second indexed place", "confirmed location label"]}


if __name__ == "__main__":
    rows = fixture()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=sys.argv[1] if len(sys.argv)>1 else None)
        print(json.dumps([run(browser, rows, dpr, zone) for dpr,zone in
                          [(1, "America/Los_Angeles"), (1.5, "Asia/Shanghai")]] +
                         [city_search(browser,rows["matches"],reference) for reference in (True,False)], indent=2))
