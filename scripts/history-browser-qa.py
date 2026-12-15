"""Production history UI using synthetic records and IPC. Never touch the user's DB or clipboard."""
from copy import deepcopy
from datetime import date, timedelta
import importlib.util
import json
from pathlib import Path
from urllib.parse import urlparse

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / 'app/dist'
spec = importlib.util.spec_from_file_location('ui', ROOT / 'scripts/ui-experience-browser-qa.py')
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)


def fixture():
    data = ui.fixture()
    samples = [
        ('email', '邮件沟通', '大家好，周五的产品评审会改到下午三点。请大家提前把演示材料发给我。\n\n如果会议室尚未确认，请先不要发送邀请。'),
        ('technical', '技术沟通', '语音识别的 API 已经接通了，接下来要测试不同麦克风在嘈杂环境下的表现。'),
        ('chat', '聊天消息', '我到楼下了，帮你带了一杯燕麦拿铁。你在几楼？'),
        ('document', '文档写作', '这次访谈中，用户提到最多的是希望更快地找到之前的口述。' * 10 + '会议纪要先发给小组，明天一起看。'),
        ('auto', '自动', '明天出门前记得带上电脑充电器、耳机和转接头。'),
        ('email', '邮件沟通', '谢谢你分享的资料。我已经把修改建议整理在附件里，麻烦有空的时候看一下。'),
    ]
    details = []
    for i in range(47):
        d = deepcopy(data['details'][i % len(data['details'])])
        mid, name, text = samples[i % len(samples)]
        local = (date(2026, 11, 10) - timedelta(days=i // 3)).isoformat()
        sid, source, output = f'test-{i}', f'source-{i}', f'output-{i}'
        mode = dict(modeId=mid, name=name, rules='', revision=1, baseMode='light')
        d['session'].update(id=sid, endedAt=f'{local}T{7-i%3*2:02d}:{(28+i*7)%60:02d}:00Z',
                            captureDurationMs=[26000,19000,8000,91000,12000,19000][i%6], endLocalDate=local,
                            modeSnapshot=mode, currentSourceId=source, currentOutputId=output)
        raw = '嗯，那个大家好，周五的产品评审会改到下午三点，在松林厅，松林厅还没确认就先别发邀请。' if i == 0 else text
        d['source'].update(id=source, sessionId=sid, items=[dict(id=sid, text=raw, isFinal=True)])
        d['output'].update(id=output, sessionId=sid, sourceRevisionId=source, modeSnapshot=mode,
                           blocks=[dict(id=sid, text=text, sourceRefs=[sid])])
        d['_title'] = text[:40]
        details.append(d)
    data.update(details=details, detail=details[0], activityDays=[dict(date='2026-11-10', count=3)])
    return data


def check(browser, out):
    page = browser.new_page(viewport={'width': 1360, 'height': 900}, reduced_motion='reduce',
                            locale='zh-CN', timezone_id='Asia/Shanghai')
    page.set_default_timeout(5000)
    errors = []
    page.on('pageerror', lambda error: errors.append(str(error)))
    page.add_init_script(ui.BRIDGE.replace('__FIXTURE__', json.dumps(fixture(), ensure_ascii=False)))

    def route(request):
        url = urlparse(request.request.url)
        path = (DIST / (url.path.lstrip('/') or 'index.html')).resolve()
        if url.hostname != '127.0.0.1' or not path.is_relative_to(DIST) or not path.is_file():
            errors.append(url.path)
            return request.abort()
        request.fulfill(path=path, content_type={'.css':'text/css', '.js':'text/javascript',
            '.html':'text/html', '.woff2':'font/woff2', '.svg':'image/svg+xml'}.get(path.suffix))

    page.route('**/*', route)
    page.clock.set_fixed_time('2026-11-10T08:30:00Z')
    page.goto('http://127.0.0.1')
    widths = [(1360,900),(1220,820),(1024,768),(720,560),(375,812),(320,720)]

    def record(tag, sizes=widths):
        for w,h in sizes:
            page.set_viewport_size(dict(width=w,height=h))
            page.locator('.app-main').evaluate('e => e.scrollTop=0')
            page.evaluate('document.fonts.ready')
            page.wait_for_timeout(100)
            page.screenshot(path=out/f'{tag}-{w}.png', animations='disabled')
            assert page.locator('main').evaluate('m=>m.scrollWidth<=m.clientWidth+1'), (tag, w)
            assert page.locator('main').evaluate("""m=>[...m.querySelectorAll('button,.surface,input')].every(e=>{
                const b=e.getBoundingClientRect(),r=m.getBoundingClientRect();
                return !b.width || (b.left>=r.left-1 && b.right<=r.right+1)})"""), (tag,w)
        page.set_viewport_size(dict(width=1360,height=900))

    def button(label):
        return page.get_by_role('button',name=label,exact=True)

    def copied():
        return page.evaluate("window.__speakmodeQA.ledger.filter(c=>c.name==='result.copy').at(-1).payload")

    rows = page.locator('.history-record-button')
    search = page.get_by_role('searchbox', name='搜索口述记录')
    page.evaluate('window.__speakmodeQA.delayHistory=true')
    page.locator('.activity-grid [title]').last.click()
    page.wait_for_function('window.__speakmodeQA.pendingHistory.length===1')
    expect(page.locator('.history-list-scroll')).to_have_attribute('aria-busy','true')
    expect(rows).to_have_count(0)
    expect(button('复制全文')).to_have_count(0)
    page.evaluate('''() => {
      const qa=window.__speakmodeQA;
      qa.delayHistory=false;qa.failHistory=true;qa.pendingHistory.shift()();
    }''')
    expect(page.get_by_text('未能读取记录',exact=True)).to_be_visible()
    expect(rows).to_have_count(0)
    page.evaluate('window.__speakmodeQA.failHistory=false')
    button('重试').click()
    expect(rows).to_have_count(3)
    expect(page.locator('.history-count')).to_have_text('3 条')
    button('重置').click()
    expect(rows).to_have_count(20)
    search.blur()
    record('history')
    button('复制全文').click()
    expect(page.locator('.copy-primary')).to_have_text('已复制')
    assert copied()['outputRevisionId'] == 'output-0' and not copied()['sourceOnly']
    button('打开记录').click()
    page.locator('.history-detail').wait_for()
    record('history-detail')
    button('识别稿').click()
    expect(page.locator('.history-current')).to_contain_text('松林厅')
    button('复制识别稿').click()
    expect(page.locator('.copy-primary')).to_have_text('已复制')
    assert copied()['sourceOnly'] and copied()['sourceRevisionId']=='source-0'
    button('成稿').click()
    page.locator('.history-compare-toggle').click()
    expect(page.locator('.history-full-comparison')).to_be_visible()
    record('history-compare', [(1220,1050),(375,812)])
    page.keyboard.press('Control+f')
    expect(search).to_be_focused()
    search.fill('松林厅')
    expect(rows).to_have_count(1)
    search.press('Enter')
    expect(button('识别稿')).to_have_attribute('aria-pressed','true')
    expect(page.locator('.history-hit-nav')).to_contain_text('1 / 2')
    button('下一处匹配').click()
    expect(page.locator('.history-hit-nav')).to_contain_text('2 / 2')
    button('上一处匹配').click()
    record('history-source', [(1220,820),(375,812)])
    search.fill('ＡＰＩ')
    expect(rows).to_have_count(8)
    expect(rows.first.locator('mark').first).to_have_text('API')
    search.press('Enter')
    expect(page.locator('.history-current mark').first).to_have_text('API')
    search.fill('zzz-no-match')
    expect(button('查看全部记录')).to_be_visible()
    button('查看全部记录').click()
    expect(rows).to_have_count(20)
    page.locator('.history-filters button').first.click()
    button('近 7 天').click()
    expect(page.locator('.history-count')).to_have_text('21 条')
    button('载入更多').click()
    expect(rows).to_have_count(21)
    page.get_by_role('combobox',name='按场合筛选').click()
    page.get_by_role('option',name='技术沟通',exact=True).click()
    expect(rows).to_have_count(4)
    search.fill('麦克风')
    expect(page.locator('.history-count')).to_have_text('4 条')
    record('history-filter', [(1220,820),(375,812)])
    page.locator('.history-filters button').first.click()
    page.get_by_label('指定日期').fill('2026-11-09')
    button('查看当天记录').click()
    expect(button('查看全部记录')).to_be_visible()
    button('重置').click()
    expect(rows).to_have_count(20)
    rows.nth(3).focus()
    expect(page.locator('.history-preview')).to_contain_text('这次访谈')
    page.evaluate('window.__speakmodeQA.rejectCopy=true')
    button('复制全文').click()
    field = page.get_by_role('textbox',name='需要复制的结果')
    expect(field).to_be_visible()
    assert len(field.input_value())>160 and '会议纪要' in field.input_value()
    assert copied()['outputRevisionId']=='output-3' and not copied()['sourceOnly']
    field.press('Escape')
    expect(field).to_be_hidden()
    page.set_viewport_size(dict(width=375,height=812))
    rows.nth(3).click()
    button('返回列表').click()
    expect(rows.nth(3)).to_be_focused()
    page.locator('.history-preferences').click()
    expect(page.locator('#keep-history')).to_be_in_viewport()
    assert not errors, errors
    page.close()


if __name__ == '__main__':
    out = ROOT / '.validation' / 'history-browser'
    out.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel='msedge', headless=True, ignore_default_args=['--hide-scrollbars'])
        check(browser, out)
        browser.close()
    print('PASS: synthetic history, search, filters, navigation, clipboard recovery and responsive layout')
