"""Check production window loading, captions, fallback fonts and tray intents.

Run after npm --prefix app run build. All HTTP requests are intercepted from
app/dist. The browser has no access to native state, audio or cloud services.
"""
from pathlib import Path
import json
from urllib.parse import urlparse

from playwright.sync_api import expect, sync_playwright

DIST = Path(__file__).resolve().parents[1] / "app" / "dist"
ORIGIN = "http://127.0.0.1"
RECORDER = """
window.isTauri=true;
const modes=['auto','checklist','email','ai_task','chat','document','technical'].map((id,index)=>({
  id, name:id, builtin:true, rules:'', baseMode:'auto', revision:index+1
}));
const session=window.mockSession={sessionId:'isolated',generation:4,state:'recording',captureReady:true,
  workerReleased:false,level:0,asrAttemptId:'asr',captions:[],modeSnapshot:{modeId:'auto'}};
const snapshot={session,modes,sequence:0,recorderCaptionsEnabled:true};
let channel;
window.ledger=[];
window.emit=(kind,payload)=>channel.onmessage({kind,payload:structuredClone(payload),sequence:kind==='level'?0:++snapshot.sequence});
window.cancelSession=()=>{session.cancelPending=true;emit('session',session);};
window.caption=(text,revision)=>{
  session.captions=[{id:'a',text,revision,final:false,captureOrder:0}];
  session.captionRenderToken='token';
  emit('session',session);
};
window.__TAURI_INTERNALS__={
  transformCallback:()=>1,unregisterCallback:()=>{},
  invoke:async(command,args)=>{
    if(command==='subscribe_state'){channel=args.channel;return structuredClone(snapshot);}
    const {name,payload}=args.request;
    ledger.push({name,payload});
    if(name==='state.snapshot')return structuredClone(snapshot);
    if(['window.resizeRecorder','session.captionRendered','session.selectMode'].includes(name))return null;
    throw Error('Unexpected command: '+name);
  }
};
"""


def check(browser, recorder, motion="reduce"):
    errors, assets = [], {}
    page = browser.new_page(viewport={"width": 344, "height": 420} if recorder else {"width": 1220, "height": 820},
                            locale="zh-CN", reduced_motion=motion, service_workers="block")
    page.set_default_timeout(5000)
    page.on("pageerror", lambda error: errors.append(str(error)))

    def local(route):
        url = urlparse(route.request.url)
        path = (DIST / (url.path.lstrip("/") or "index.html")).resolve()
        if url.hostname != "127.0.0.1" or not path.is_relative_to(DIST) or not path.is_file():
            errors.append(route.request.url)
            return route.abort()
        assets[path.name] = path.stat().st_size
        mime = {".js": "text/javascript", ".css": "text/css", ".woff2": "font/woff2"}.get(path.suffix)
        route.fulfill(path=path, content_type=mime)

    page.route("**/*", local)
    if recorder:
        page.add_init_script(RECORDER)
    page.goto(ORIGIN + ("/?window=recorder" if recorder else "/"), wait_until="networkidle")
    expect(page.locator(".recorder-toolbar" if recorder else ".home-hero")).to_be_visible()
    page.evaluate("document.fonts.ready")
    initial = {ext: sum(size for name, size in assets.items() if name.endswith(ext)) for ext in (".js", ".css", ".woff2")}
    assert "SpeakModeUI-VF.woff2" in assets and "SourceHanSansCN-VF.woff2" not in assets, assets
    excluded = ("HistoryPage-", "SettingsPage-", "DictionaryPage-", "OnboardingFlow-",
                "PersonalizationPage-", "ModesPage-", "App-" if recorder else "RecorderWindow-")
    assert not any(name.startswith(excluded) for name in assets), assets

    if recorder:
        # The transparent gutter is part of the native window, not a white canvas.
        assert page.evaluate("""[document.documentElement, document.body, document.querySelector('#root > .radix-themes')]
          .every(el=>getComputedStyle(el).backgroundColor==='rgba(0, 0, 0, 0)')""")
        toolbar = page.locator(".recorder-toolbar")
        assert toolbar.evaluate("el=>[el.offsetWidth,el.offsetHeight]") == [274, 48]
        expect(toolbar.locator(".recorder-live-dot")).to_be_visible()
        expect(toolbar.locator(".recorder-level-bars span:visible")).to_have_count(13)
        page.evaluate("caption('实时字幕',1)")
        strip = page.locator(".recorder-caption-viewport")
        expect(strip).to_have_text("实时字幕")
        page.wait_for_function("ledger.some(x=>x.name==='session.captionRendered')")
        page.evaluate("emit('level',{sessionId:'isolated',generation:4,level:0.3})")
        page.wait_for_function("""[...document.querySelectorAll('.recorder-level-bars span')]
          .some(bar=>parseFloat(bar.style.transform.slice(7))>0.15)""")
        strip.click()
        page.evaluate("caption('龘',2)")
        expect(strip).to_have_text("实时字幕")
        page.get_by_role("button", name="返回实时").click()
        expect(strip).to_have_text("龘")
        page.evaluate("document.fonts.ready")
        assert "SourceHanSansCN-VF.woff2" in assets
        # Expanded reading includes the unchanged prefix. Bad offsets and
        # unrelated attempts each require one snapshot, never a text splice.
        page.evaluate("""() => {
          const session=window.mockSession;
          session.captions=Array.from({length:20},(_,i)=>({id:i?'c'+i:'a',captureOrder:i,
              text:'第'+i+'段字幕。句'+i+'。',revision:3,final:i<19}));
          emit('session',session);
          session.captions[19]={...session.captions[19],text:'末句更新',revision:4};
          emit('session',{...session,captionStart:19,captions:session.captions.slice(19)});
          emit('session',{...session,captionStart:20,captions:[]});
        }""")
        expect(strip).to_contain_text("末句更新")
        expect(strip.locator(".recorder-caption-segment")).to_have_count(8)
        # Wait for the follow transition and check that the chevron doesn't hide the newest glyph.
        page.wait_for_function("""() => {
          const rect=s=>document.querySelector('.recorder-caption-'+s).getBoundingClientRect();
          return Math.abs(rect('track').right-rect('line').right)<1 && rect('line').right<rect('chevron').left;
        }""")
        strip.click()
        expect(strip.locator(".recorder-caption-segment")).to_have_count(20)
        expect(strip).to_contain_text("句0。")
        line = strip.locator(".recorder-caption-line")
        strip.press("End")
        assert line.evaluate("el=>el.scrollTop>0 && el.scrollTop+el.clientHeight>=el.scrollHeight-1")
        strip.press("Home")
        assert line.evaluate("el=>el.scrollTop") == 0
        page.evaluate("""() => {
          const session=window.mockSession;
          session.captions.push({id:'c20',text:'追加一句',revision:1,final:false,captureOrder:20});
          emit('session',{...session,captionStart:20,captions:session.captions.slice(20)});
        }""")
        expect(strip).not_to_contain_text("追加一句")
        expect(page.locator(".recorder-caption-reading")).to_have_attribute("data-unread", "true")
        page.get_by_role("button", name="返回实时").click()
        expect(strip).to_contain_text("追加一句")
        # Reading an expanded caption pauses following. Escape resumes without
        # losing keyboard focus, including before any new captions arrive.
        strip.press("Enter")
        expect(strip).to_have_attribute("aria-expanded", "true")
        expect(page.get_by_role("button", name="返回实时")).to_be_visible()
        strip.press("Escape")
        expect(strip).to_be_focused()
        expect(page.locator(".recorder-caption")).to_have_attribute("data-following", "true")
        assert not page.evaluate("ledger.some(x=>x.name==='state.snapshot')")
        for number, bad in enumerate([{"captionStart": 45}, {"captionStart": 20, "asrAttemptId": "wrong"}], 1):
            page.evaluate("""bad => {
              const session=window.mockSession;
              session.captions.at(-1).text+='好';
              session.captions.at(-1).revision++;
              emit('session',{...session,...bad,captions:[{...session.captions.at(-1),text:'忽略这条'}]});
            }""", bad)
            page.wait_for_function("count=>ledger.filter(x=>x.name==='state.snapshot').length===count", arg=number)
            expect(strip).to_contain_text("追加一句" + "好"*number)
            expect(strip).not_to_contain_text("忽略这条")
        page.evaluate("emit('recorder.openMode',{sessionId:'isolated',generation:4})")
        menu = page.get_by_role("menu")
        expect(menu).to_be_visible()
        expect(menu.get_by_role("menuitemradio").first).to_be_focused()
        assert menu.evaluate("""el=>{
          const r=el.getBoundingClientRect(), bar=document.querySelector('.recorder-toolbar').getBoundingClientRect();
          const options=el.querySelector('.recorder-mode-options');
          return r.top>=0 && r.bottom<=bar.top && Math.abs(r.left-bar.left)<1 && r.width===bar.width
            && options.clientHeight>=options.scrollHeight;
        }""")
        page.keyboard.press("ArrowDown")
        page.keyboard.press("Enter")
        expect(menu).to_have_count(0)
        page.evaluate("emit('recorder.openMode',{sessionId:'isolated',generation:4})")
        expect(menu).to_be_visible()
        page.evaluate("cancelSession()")
        expect(menu).to_have_count(0)
        expect(page.locator(".recorder-phase")).to_have_text("正在取消")
        expect(page.locator(".recorder-finish")).to_have_count(0)
        expect(page.locator(".recorder-live-dot,.recorder-level-bars")).to_have_count(0)
        ledger = page.evaluate("ledger")
        assert sum(item["name"] == "session.captionRendered" for item in ledger) == 1
        chosen = [item["payload"] for item in ledger if item["name"] == "session.selectMode"]
        assert len(chosen) == 1 and chosen[0]["modeId"] == "checklist" and chosen[0]["revision"] == 2, chosen
        assert all(item["name"] in ("session.captionRendered", "session.selectMode", "window.resizeRecorder", "state.snapshot") for item in ledger)
    else:
        for title, selector in [("历史记录", ".history-page"), ("快捷指令", ".mode-library"),
                                ("词典", ".dictionary-page"), ("个性化", ".personalization-notice"),
                                ("设置", ".settings-page"), ("首页", ".home-hero")]:
            page.locator(".main-nav").get_by_role("button", name=title, exact=True).click()
            expect(page.locator(selector)).to_be_visible()
        assert not any(name.startswith("RecorderWindow-") for name in assets)
    page.close()
    assert not errors, errors
    return initial


if __name__ == "__main__":
    with sync_playwright() as p:
        browser = p.chromium.launch(channel="msedge", headless=True)
        try:
            print(json.dumps({"home": check(browser, False), "recorder": check(browser, True),
                              "recorderNormalMotion": check(browser, True, "no-preference")}))
        finally:
            browser.close()
