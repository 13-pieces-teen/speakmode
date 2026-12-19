"""Onboarding browser checks against a built SpeakMode frontend with synthetic IPC.

No real microphone, credentials, provider, OS shortcuts or host text entry. A
fresh browser context is used for each case. Screenshots include synthetic data.
"""
import argparse
import hashlib
import importlib.util
import json
import re
import traceback
from pathlib import Path
from urllib.parse import urlparse

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / 'scripts/onboarding-browser-fixture.html'
PROVIDERS = ROOT / 'scripts/provider-model-browser-qa.py'
DIST = ROOT / 'app/dist'
spec = importlib.util.spec_from_file_location('base', ROOT / 'scripts/restore-delivery-browser-qa.py')
base = importlib.util.module_from_spec(spec)
spec.loader.exec_module(base)


def fixture_bridge(fresh=False):
    # Use the same synthetic command handlers as the interactive Vite fixture.
    # Its toolbar and /src/main.tsx import never enter the production page.
    script = FIXTURE.read_text(encoding='utf-8')
    ipc = script.split('// BEGIN SYNTHETIC IPC', 1)[1].split('// END SYNTHETIC IPC', 1)[0]
    assert "import('/src/main.tsx')" not in ipc
    if fresh:
        catalog_spec = importlib.util.spec_from_file_location('provider_fixture', PROVIDERS)
        providers = importlib.util.module_from_spec(catalog_spec)
        catalog_spec.loader.exec_module(providers)
        ipc = 'window.__onboardingProviderCatalog=' + json.dumps(providers.PROVIDER_CATALOG) + ';\n' + ipc
    return '(() => {\n' + ipc + '\n})();'


def state(page, expression):
    return page.evaluate(f'() => {{const q=window.__onboardingQA;return {expression};}}')


def calls(page, name):
    return page.evaluate('name => window.__onboardingQA.ledger.filter(c=>c.name===name).map(c=>c.payload)', name)


def step(page, name):
    expect(page.locator(f'.ob-window[data-step="{name}"]')).to_be_visible()
    assert state(page, 'q.snapshot.onboarding.progress.step') == name


def activate(page, selector='.ob-primary', keyboard=False):
    button = page.locator(selector)
    expect(button).to_be_visible()
    expect(button).to_be_enabled()
    if not keyboard:
        button.click()
        return
    # Traverse the real focus order (including the setup form) before activation.
    for _ in range(80):
        if button.evaluate('el => el === document.activeElement'):
            page.keyboard.press('Enter')
            return
        page.keyboard.press('Tab')
    raise AssertionError(f'Keyboard could not reach {selector}')


def record(page, lesson, keyboard=False):
    step(page, lesson)
    expect(page.locator('.ob-primary')).to_be_disabled()
    activate(page, '.ob-record-button', keyboard)
    page.wait_for_function("window.__onboardingQA.snapshot.session?.state === 'recording'")
    current = state(page, 'q.snapshot.session')
    assert current['onboardingLesson'] == lesson and current['captureReady']
    assert current['modeSnapshot']['modeId'] == ('auto' if lesson == 'chat' else 'checklist')
    expect(page.locator('.ob-primary')).to_be_disabled()
    activate(page, '.ob-record-button', keyboard)
    page.wait_for_function("window.__onboardingQA.snapshot.session?.workerReleased === true")
    return state(page, 'q.snapshot.session')


def review(page, fallback=False):
    result = page.locator('.ob-result-text')
    expect(result).to_be_visible()
    detail = state(page, 'q.details[q.snapshot.session.sessionId]')
    original = detail['source']['items'][0]['text']
    output = detail['output']
    expect(result).to_have_text(output['blocks'][0]['text'])
    if fallback:
        assert output['rewriteFallback'] == 'timeout'
        expect(result).to_have_text(original)
        expect(page.locator('.ob-retry-rewrite')).to_be_visible()
    else:
        assert not output.get('rewriteFallback')
        expect(page.locator('.ob-source blockquote')).to_have_text(original)
    expect(page.locator('.ob-primary')).to_be_enabled()
    return output['id']


def accept(page, destination='ready', keyboard=False, fallback_revision=None):
    before = state(page, 'q.snapshot.onboarding.progress')
    current = state(page, 'q.snapshot.session')
    transitions = len(calls(page, 'onboarding.step'))
    activate(page, '.ob-optional' if destination == 'document' else '.ob-primary', keyboard)
    step(page, destination)
    payload = calls(page, 'onboarding.acceptLesson')[-1]
    assert payload['sessionId'] == current['sessionId'] and payload['expectedGeneration'] == current['generation']
    assert payload['expectedVersion'] == before['version'] and payload['nextStep'] == destination
    assert payload.get('acceptedFallbackRevisionId') == fallback_revision
    assert len(calls(page, 'onboarding.step')) == transitions, 'Acceptance must advance in one command'
    after = state(page, 'q.snapshot.onboarding.progress')
    assert after['version'] == before['version'] + 1 and before['step'] in after['completedLessons']


def finish(page, lessons):
    step(page, 'ready')
    activate(page)
    expect(page.locator('.home-hero')).to_be_visible()
    progress = state(page, 'q.snapshot.onboarding.progress')
    assert progress['completedAt'] and not progress['autoShow']
    assert progress['completedLessons'] == lessons
    assert len(calls(page, 'onboarding.finish')) == 1


def quick_start(page, capture):
    for name in ('welcome', 'setup', 'shortcut'):
        step(page, name)
        expect(page.locator('.ob-primary')).to_be_enabled()
        capture(name)
        activate(page)
    assert not calls(page, 'session.start') and state(page, 'q.snapshot.onboarding.shortcutPresses') == 0
    record(page, 'chat')
    review(page)
    capture('auto-result')
    accept(page)
    capture('ready')
    finish(page, ['chat'])
    assert len(calls(page, 'session.start')) == 1


def change_shortcut(page, capture):
    step(page, 'shortcut')
    state(page, 'q.pressShortcut()')
    expect(page.locator('.ob-key-tested')).to_be_visible()
    activate(page, '.shortcut-change')
    field = page.locator('.shortcut-capture')
    expect(field).to_be_focused()
    expect(page.locator('.ob-primary')).to_be_disabled()
    expect(page.locator('.ob-exit')).to_be_disabled()
    field.press('F8')
    activate(page, '.shortcut-apply')
    expect(page.locator('.ob-large-key')).to_have_text('F8')
    expect(page.locator('.ob-key-tested')).to_have_count(0)
    expect(page.locator('.ob-primary')).to_be_enabled()
    assert state(page, 'q.snapshot.onboarding.shortcutPresses') == 0
    state(page, 'q.pressShortcut()')
    expect(page.locator('.ob-key-tested')).to_be_visible()
    assert not calls(page, 'session.start')
    activate(page)
    step(page, 'chat')
    expect(page.locator('.ob-keycap')).to_have_text('F8')
    capture('updated-key')


def optional_keyboard(page, capture):
    step(page, 'welcome')
    activate(page, keyboard=True)
    step(page, 'setup')
    activate(page, keyboard=True)
    step(page, 'shortcut')
    before = page.locator('.ob-primary').inner_text()
    state(page, 'q.pressShortcut()')
    expect(page.locator('.ob-primary')).not_to_have_text(before)
    assert not calls(page, 'session.start')
    capture('shortcut-tested')
    activate(page, keyboard=True)
    record(page, 'chat', keyboard=True)
    review(page)
    accept(page, 'document', keyboard=True)
    capture('checklist-prompt')
    record(page, 'document', keyboard=True)
    review(page)
    capture('checklist-result')
    accept(page, keyboard=True)
    capture('two-lessons-ready')
    finish(page, ['chat', 'document'])
    assert len(calls(page, 'session.start')) == 2


def demo(page, capture):
    step(page, 'welcome')
    examples = page.locator('.ob-demo')
    original = examples.locator('.ob-speech').inner_text()
    outputs = {}
    for name in ['智能整理', '列成清单', '写成邮件', '给 AI 的任务']:
        button = examples.get_by_role('button', name=name, exact=True)
        button.click()
        expect(button).to_have_attribute('aria-pressed', 'true')
        expect(examples.locator('.ob-speech')).to_have_text(original)
        outputs[name] = examples.locator('.ob-demo-result p').inner_text().strip()
    assert all(outputs.values())
    assert len(set(outputs.values())) == 4, 'Each local demo should change the example'
    capture('local-demo')
    assert not any(calls(page, name) for name in ['session.start', 'mode.preview', 'mode.setDefault',
                                                  'history.rewrite', 'personalization.compare', 'preferences.update'])
    assert state(page, 'q.snapshot.preferences.defaultModeId') == 'auto'


def unavailable(page, capture):
    step(page, 'welcome')
    state(page, 'q.setNoDevice(true)')
    activate(page)
    step(page, 'setup')
    primary = page.locator('.ob-primary')
    expect(page.locator('.ob-device-status')).to_contain_text('没有可用麦克风')
    expect(primary).to_be_disabled()
    capture('missing-device')
    state(page, 'q.setNoDevice(false)')
    expect(page.locator('.ob-device-status')).to_contain_text('已找到录音设备')
    expect(primary).to_be_enabled()
    assert not calls(page, 'session.start')
    activate(page)
    step(page, 'shortcut')


def fresh_setup(page, capture):
    activate(page)
    step(page, 'setup')
    expect(page.locator('.ob-device-status')).to_contain_text('已找到录音设备')
    provider = state(page, 'q.snapshot.provider')
    config = provider['config']
    assert config['provider'] == config['rewriteProvider'] == 'aliyun'
    assert config['region'] is None and not provider['configured']
    assert not provider['asrCredentialConfigured'] and not provider['rewriteCredentialConfigured']
    expect(page.locator('#provider-asr-provider')).to_have_text('阿里云百炼')
    expect(page.locator('#provider-rewrite-provider')).to_have_text('阿里云百炼')
    save = page.get_by_role('button', name='保存服务配置', exact=True)
    region = page.locator('#provider-region')
    key = page.locator('#provider-api-key')
    primary, leave = page.locator('.ob-primary'), page.locator('.ob-exit')
    expect(leave).to_be_enabled()
    expect(primary).to_be_disabled()
    expect(save).to_be_disabled()
    expect(key).to_be_hidden()
    expect(region).to_have_text('请选择账号地域')
    capture('unconfigured')

    region.click()
    page.get_by_role('option', name='中国内地（北京）', exact=True).click()
    expect(leave).to_be_disabled()
    expect(primary).to_be_disabled()
    expect(key).to_be_hidden()
    expect(save).to_be_enabled()
    save.click()
    expect(key).to_be_enabled()
    expect(key).to_be_focused()
    expect(leave).to_be_enabled()
    expect(primary).to_be_disabled()
    configured = calls(page, 'provider.configure')
    assert len(configured) == 1 and configured[0]['expectedVersion'] == config['version']
    assert configured[0]['config'] == {**config, 'region': 'beijing'}
    capture('region-saved')

    # Create an ephemeral test value exclusively in the isolated browser. Never
    # return it to the runner, embed it in the test source or capture a filled form.
    key.evaluate("""input => {
        const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
        setter.call(input, crypto.randomUUID());
        input.dispatchEvent(new Event('input', {bubbles:true}));
    }""")
    expect(leave).to_be_disabled()
    expect(primary).to_be_disabled()
    page.get_by_role('button', name='保存 API Key', exact=True).click()
    expect(primary).to_be_enabled()
    expect(leave).to_be_enabled()
    assert key.evaluate("input => input.value === ''")
    stored = calls(page, 'credential.set')
    assert len(stored) == 1 and 'secret' not in stored[0]
    assert stored[0]['stage'] == 'asr' and stored[0]['providerAccountRef'] == 'aliyun'
    assert stored[0]['expectedProviderVersion'] == config['version'] + 1
    saved = state(page, 'q.snapshot.provider')
    assert saved['configured'] and saved['asrCredentialConfigured'] and saved['rewriteCredentialConfigured']
    assert not calls(page, 'session.start')
    activate(page)
    step(page, 'shortcut')
    capture('shortcut')


def resume(page, capture):
    step(page, 'welcome')
    activate(page)
    step(page, 'setup')
    activate(page)
    step(page, 'shortcut')
    activate(page, '.ob-exit')
    expect(page.locator('.home-hero')).to_be_visible()
    assert len(calls(page, 'onboarding.dismiss')) == 1
    assert not state(page, 'q.snapshot.onboarding.progress.completedAt')
    page.reload()
    expect(page.locator('.home-hero')).to_be_visible()
    assert not calls(page, 'onboarding.open'), 'Paused guide must not auto-open'
    capture('resume-entry')
    page.locator('.environment-banner button').filter(has_text=re.compile('继续|恢复|引导')).click()
    step(page, 'shortcut')
    assert not calls(page, 'session.start')
    capture('resumed')


def skip_second(page, capture):
    step(page, 'document')
    expect(page.locator('.ob-primary')).to_be_disabled()
    capture('before-skip')
    activate(page, '.ob-skip-lesson')
    step(page, 'ready')
    assert calls(page, 'onboarding.step')[-1]['step'] == 'ready'
    assert not calls(page, 'onboarding.acceptLesson') and not calls(page, 'session.start')
    finish(page, ['chat'])


def confirm_fallback(page, capture):
    state(page, 'q.fallback=true')
    record(page, 'chat')
    revision = review(page, fallback=True)
    capture('source-confirmation')
    accept(page, fallback_revision=revision)
    assert not calls(page, 'history.rewrite')
    finish(page, ['chat'])


def retry_fallback(page, capture):
    state(page, 'q.fallback=true')
    record(page, 'document')
    original = review(page, fallback=True)
    state(page, 'q.reviewFailure=true')
    activate(page, '.ob-retry-rewrite')
    page.wait_for_function("window.__onboardingQA.ledger.some(c=>c.name==='history.cancelCandidate')")
    assert not calls(page, 'revision.adopt')
    assert review(page, fallback=True) == original
    capture('rejected-draft')
    activate(page, '.ob-retry-rewrite')
    page.wait_for_function("window.__onboardingQA.ledger.some(c=>c.name==='revision.adopt')")
    saved = review(page)
    rewrite = calls(page, 'history.rewrite')[-1]
    adopted = calls(page, 'revision.adopt')[-1]
    assert saved == rewrite['runId'] == adopted['candidateId']
    assert rewrite['modeId'] == 'checklist' and adopted['expectedCurrentRevisionId'] == original
    assert len(calls(page, 'session.start')) == 1
    capture('revised')
    accept(page)
    finish(page, ['chat', 'document'])


def retry_save(page, capture):
    state(page, 'q.saveFailure=true')
    failed = record(page, 'chat')
    assert failed['canRetrySave'] and failed['pendingCommitId']
    retry = page.get_by_role('button', name=re.compile('重试保存|重新保存'))
    expect(retry).to_be_enabled()
    expect(page.locator('.ob-primary')).to_be_disabled()
    capture('pending-save')
    retry.click()
    review(page)
    payload = calls(page, 'result.retrySave')[-1]
    assert payload['pendingCommitId'] == failed['pendingCommitId']
    assert payload['sessionId'] == failed['sessionId'] and payload['expectedGeneration'] == failed['generation']
    assert len(calls(page, 'session.start')) == 1 and not calls(page, 'history.rewrite')
    capture('saved')
    accept(page)
    finish(page, ['chat'])


CASES = {
    'shortcut-change': (change_shortcut, 'shortcut', 720, 560),
    'fresh-setup': (fresh_setup, 'welcome', 720, 560),
    'quick-start': (quick_start, 'welcome', 1220, 820),
    'quick-start-narrow': (quick_start, 'welcome', 720, 560),
    'keyboard-and-checklist': (optional_keyboard, 'welcome', 1220, 820),
    'local-demo': (demo, 'welcome', 720, 560),
    'missing-device': (unavailable, 'welcome', 720, 560),
    'pause-resume': (resume, 'welcome', 1220, 820),
    'skip-checklist': (skip_second, 'document', 720, 560),
    'confirm-fallback': (confirm_fallback, 'chat', 720, 560),
    'retry-rewrite': (retry_fallback, 'document', 1220, 820),
    'retry-save': (retry_save, 'chat', 720, 560),
}


def run_case(browser, args, name, receipt):
    action, initial, width, height = CASES[name]
    row = dict(name=name, status='RUNNING', width=width, height=height, screenshots=[], requests=[], errors=[])
    receipt['tests'].append(row)
    context = browser.new_context(viewport={'width': width, 'height': height},
                                  locale='zh-CN', reduced_motion='reduce', service_workers='block')
    fresh = action is fresh_setup
    context.add_init_script(fixture_bridge(fresh))
    origin = urlparse(args.url)

    def restrict(route):
        parsed = urlparse(route.request.url)
        if parsed.scheme != origin.scheme or parsed.netloc != origin.netloc:
            row['requests'].append(route.request.url)
            route.abort()
        else:
            route.continue_()

    context.route('**/*', restrict)
    page = context.new_page()
    page.set_default_timeout(6000)
    page.on('pageerror', lambda error: row['errors'].append(str(error)))

    def capture(tag):
        path = args.out / f'{name}-{tag}.png'
        page.evaluate('document.fonts.ready')
        page.screenshot(path=str(path), animations='disabled')
        row['screenshots'].append(path.name)
        assert page.evaluate('document.documentElement.scrollWidth <= innerWidth + 1')
        assert not page.locator('.environment-error').count()
        overflow = page.locator('.ob-window').evaluate_all("""windows => windows.flatMap(root =>
            [...root.querySelectorAll('button, .ob-result-text, .ob-source blockquote')].filter(el => {
              const r = el.getBoundingClientRect(), s = getComputedStyle(el);
              return r.width > 0 && s.visibility === 'visible' && (r.left < -2 || r.right > innerWidth + 2);
            }).map(el => el.innerText))""")
        assert not overflow, overflow

    try:
        query = '?qaFresh=1' if fresh else '' if initial == 'welcome' else f'?qaStep={initial}'
        page.goto(args.url + query, wait_until='networkidle')
        step(page, initial)
        assert len(calls(page, 'onboarding.open')) == 1
        action(page, capture)
        assert not row['errors'] and not row['requests']
        assert not state(page, 'q.unknown'), state(page, 'q.unknown')
        assert not state(page, "q.ledger.some(c=>c.name.startsWith('delivery.')||c.name==='result.copy')")
        row['status'] = 'PASS'
    except Exception as error:
        row.update(status='FAIL', error=str(error), traceback=traceback.format_exc())
        if not fresh:
            page.screenshot(path=str(args.out / f'{name}-failure.png'), animations='disabled')
            (args.out / f'{name}-failure.html').write_text(page.content(), encoding='utf-8')
    finally:
        row['ledger'] = page.evaluate('window.__onboardingQA?.ledger ?? []')
        row['final'] = page.evaluate('window.__onboardingQA?.snapshot.onboarding')
        context.close()
        print(name, row['status'], row.get('error', ''), flush=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--url', default='http://127.0.0.1:14363')
    parser.add_argument('--serve', action='store_true', help='Launch and close an isolated Vite preview server.')
    parser.add_argument('--out', type=Path, required=True, help='A fresh directory for screenshots and receipt.json.')
    parser.add_argument('--case', choices=CASES, help='Only run one case.')
    args = parser.parse_args()
    url = urlparse(args.url)
    if url.scheme != 'http' or url.hostname != '127.0.0.1' or not url.port or url.query or url.fragment:
        parser.error('Use a local http://127.0.0.1:PORT URL without a query or fragment')
    if not (DIST / 'index.html').is_file():
        parser.error('Build app/dist first with npm --prefix app run build')
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = dict(scope=__doc__, tests=[], fixtureSha256=digest(FIXTURE), providerFixtureSha256=digest(PROVIDERS),
                   scriptSha256=digest(Path(__file__)),
                   distSha256={p.relative_to(ROOT).as_posix(): digest(p) for p in sorted(DIST.rglob('*')) if p.is_file()})
    with base.managed_preview(args.url, args.out, args.serve) as server, sync_playwright() as playwright:
        receipt['server'] = server
        browser = playwright.chromium.launch(channel='msedge', headless=True)
        receipt['browserVersion'] = browser.version
        try:
            for name in [args.case] if args.case else CASES:
                run_case(browser, args, name, receipt)
        finally:
            browser.close()
    passed = sum(row['status'] == 'PASS' for row in receipt['tests'])
    failed = len(receipt['tests']) - passed
    receipt['counts'] = {'passed': passed, 'failed': failed}
    receipt['status'] = 'FAIL' if failed else 'PASS'
    (args.out / 'receipt.json').write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding='utf-8')
    print(receipt['counts'], args.out)
    return int(bool(failed))


if __name__ == '__main__':
    raise SystemExit(main())
