"""Production shortcut and legacy scene UI with isolated synthetic IPC; no native capture or cloud quality claim."""
import hashlib
import importlib.util
import json
import traceback
from pathlib import Path
from urllib.parse import urlparse
from playwright.sync_api import expect

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('candidate_qa', ROOT / 'scripts/candidate-review-browser-qa.py')
qa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qa)
COMMANDS = [('auto', '智能整理'), ('checklist', '列成清单'), ('email', '写成邮件'), ('ai_task', '给 AI 的任务')]
LEGACY = [('chat', '聊天消息'), ('document', '文档写作'), ('technical', '技术沟通')]


def fixture(legacy=False, recorder=False, personal_collision=False):
    data = qa.fixture()
    data['details'][0]['output']['modeSnapshot'] = dict(modeId='auto',name='自动',baseMode='auto',rules='',revision=1)
    data['details'][0]['output']['writingReceipt'] = dict(scene='document',language='english',contextUsed=True,contractVersion='synthetic-scene-v1')
    snap = data['snapshot']
    snap['preferences']['defaultModeId'] = 'light' if legacy else 'auto'
    # Deliberately omit new fields: existing preference payloads must get defaults.
    snap['preferences']['appWriting'] = {'enabled': True, 'overrides': []}
    snap['modes'] = [dict(id=key, name=name, baseMode='auto', rules='', revision=1, builtin=True) for key, name in COMMANDS + LEGACY]
    snap['modes'] += [dict(id='light', name='轻整理', baseMode='light', rules='', revision=1, builtin=True), dict(id='structure', name='结构', baseMode='structure', rules='', revision=1, builtin=True)]
    snap['modes'].append(dict(id='synthetic-custom', name='邮件沟通' if personal_collision else '项目周报', baseMode='structure', rules='只组织已经说出的项目进展。', revision=3, builtin=False))
    if recorder:
        snap['session'] = dict(sessionId='scene-session', generation=7, state='recording', modeSnapshot=dict(modeId='auto', name='自动', baseMode='auto', rules='', revision=1), workerReleased=False, captureReady=True, providerReady=True, writingScene='document', writingLanguage='english', inputContextStatus='available')
    return data


EXTRA = r"""
(() => {
 const q=window.__speakmodeQA,old=window.__TAURI_INTERNALS__.invoke,copy=x=>structuredClone(x);
 q.openTray=generation=>q.channel.onmessage({sequence:++q.fixture.snapshot.sequence,kind:'recorder.openMode',payload:{sessionId:'scene-session',generation}});
 q.emitSession=patch=>{Object.assign(q.fixture.snapshot.session,patch);q.fixture.snapshot.sequence++;q.channel.onmessage({sequence:q.fixture.snapshot.sequence,kind:'session',payload:copy(q.fixture.snapshot.session)});};
 window.__TAURI_INTERNALS__.invoke=async(command,args={})=>{
  if(command==='subscribe_state'){q.channel=args.channel;return old(command,args);}
  if(command!=='app_command')return old(command,args);
  const {name,payload}=args.request;
  if(!['mode.save','session.selectMode'].includes(name))return old(command,args);
  q.ledger.push({name,payload:copy(payload)});
  if(name==='mode.save'){
   const d=payload.draft;const mode={id:d.id??'created-scenario',name:d.name,baseMode:d.baseMode,rules:d.rules,revision:(d.expectedRevision??0)+1,builtin:false};
   q.fixture.snapshot.modes=q.fixture.snapshot.modes.filter(m=>m.id!==mode.id).concat(mode);q.fixture.snapshot.sequence++;return copy(mode);
  }
  const mode=q.fixture.snapshot.modes.find(m=>m.id===payload.modeId);
  q.emitSession({modeSnapshot:{modeId:mode.id,name:mode.name,baseMode:mode.baseMode,rules:mode.rules,revision:mode.revision}});return null;
 };
})();
"""


def settings(page):
    page.get_by_role('navigation', name='主导航').get_by_role('button', name='设置', exact=True).click()
    expect(page.get_by_role('heading', name='设置', exact=True)).to_be_visible()


def preferences(page):
    return page.evaluate('window.__speakmodeQA.fixture.snapshot.preferences')


def run(browser, args, rows, errors, external):
    def case(name, action, width=1280, height=900, legacy=False, recorder=False, personal_collision=False):
        if args.case and args.case != name:
            return
        row = {'name': name, 'status': 'RUNNING'}
        rows.append(row)
        context = browser.new_context(viewport={'width': width, 'height': height}, locale='zh-CN', reduced_motion='reduce')
        context.add_init_script(qa.ui.BRIDGE.replace('__FIXTURE__', json.dumps(fixture(legacy, recorder, personal_collision), ensure_ascii=False)) + qa.EXTRA.replace('__AFTER__', json.dumps(qa.AFTER, ensure_ascii=False)) + EXTRA)
        def route(r):
            if urlparse(r.request.url).hostname not in ('127.0.0.1', None):
                external.append(r.request.url); r.abort()
            else:
                r.continue_()
        context.route('**/*', route)
        page = context.new_page()
        page.set_default_timeout(6000)
        page.on('pageerror', lambda error: errors.append({'case': name, 'error': str(error)}))
        try:
            page.goto(args.url + ('?window=recorder' if recorder else ''), wait_until='networkidle')
            if not recorder:
                expect(page.get_by_role('heading', name='最近一次口述', exact=True)).to_be_visible()
            row['observations'] = action(page)
            row['measurement'] = qa.ui.measurements(page)
            assert not row['measurement']['overflow'], row['measurement']['overflow']
            row['ledger'] = page.evaluate('window.__speakmodeQA.ledger')
            assert not [c for c in row['ledger'] if c['name'].startswith(('delivery.', 'dictionary.')) and c['name'] != 'dictionary.list']
            row['status'] = 'PASS'
        except Exception as error:
            row.update(status='FAIL', error=str(error), traceback=traceback.format_exc())
        finally:
            page.screenshot(path=str(args.out / (name + '.png')))
            (args.out / (name + '.html')).write_text(page.content(), encoding='utf-8')
            context.close()

    def library(page):
        page.get_by_role('navigation', name='主导航').get_by_role('button', name='快捷指令', exact=True).click()
        expect(page.get_by_role('heading', name='快捷指令', exact=True)).to_be_visible()

    def catalog(page):
        expect(page.locator('.home-mode-trigger')).to_have_count(0)
        library(page)
        source = page.locator('.mode-example-source p')
        original = source.inner_text()
        rendered = {}
        for key, name in COMMANDS:
            button = page.get_by_role('button', name='预览' + name, exact=True)
            button.click()
            expect(button).to_have_attribute('aria-pressed', 'true')
            expect(source).to_have_text(original)
            expect(page.locator('.mode-example-output h3')).to_have_text(name)
            rendered[key] = page.locator('.mode-example-output p').inner_text()
        assert len(set(rendered.values())) == len(COMMANDS)
        assert rendered['checklist'].count('- ') == 3 and '- 预期输出' in rendered['ai_task']
        page.get_by_role('button', name='换个示例', exact=True).click()
        expect(source).not_to_have_text(original)
        expect(page.get_by_role('button', name='设为默认')).to_have_count(0)
        assert not qa.calls(page, 'mode.setDefault') and not qa.calls(page, 'mode.preview')
        page.screenshot(path=str(args.out/'01-command-library.png'))
        page.get_by_role('button', name='设置快捷键', exact=True).click()
        choices = page.get_by_role('combobox', name='新口述默认指令', exact=True)
        expect(choices).to_contain_text('智能整理')
        for key, name in COMMANDS[1:] + [('synthetic-custom', '项目周报')]:
            choices.click()
            expect(page.get_by_role('option')).to_have_count(5)
            page.get_by_role('option', name=name, exact=True).click()
            expect(choices).to_contain_text(name)
            assert qa.calls(page, 'mode.setDefault')[-1]['payload']['modeId'] == key
        return {'sameInputPreview': rendered, 'noPreviewIpc': True, 'customInstructionAvailable': True}
    case('01-shared-command-catalog', catalog)

    def privacy_language(page):
        settings(page)
        context_toggle = page.get_by_role('switch', name='输入位置感知', exact=True)
        expect(context_toggle).not_to_be_checked()
        expect(page.locator('#input-context-privacy')).to_contain_text('不采集整页或截图')
        page.get_by_role('combobox', name='成稿语言', exact=True).select_option('english')
        expect(page.get_by_role('combobox', name='成稿语言', exact=True)).to_have_value('english')
        context_toggle.click(); expect(context_toggle).to_be_checked()
        saved = preferences(page)
        assert saved['language'] == 'auto' and saved['appWriting']['outputLanguage'] == 'english'
        assert saved['appWriting']['inputContextEnabled'] is True
        page.evaluate('window.__speakmodeQA.failNextPreference=true')
        context_toggle.click()
        expect(page.locator('[data-setting-feedback="appWriting"]')).to_contain_text('模拟保存失败')
        expect(context_toggle).to_be_checked()
        return {'optInDefaultOff': True, 'languageSeparateFromAsr': True, 'failedSaveKeepsSetting': True}
    case('02-context-opt-in-and-language', privacy_language)

    def exclusions(page):
        settings(page); page.locator('.input-context-exclusions summary').click()
        field = page.get_by_role('textbox', name='程序名', exact=True)
        field.fill('C:\\private\\Code.exe')
        page.get_by_role('button', name='排除此应用', exact=True).click()
        expect(page.locator('#input-context-exclusion-error')).to_contain_text('不包含文件路径')
        assert not qa.calls(page, 'preferences.update')
        field.fill(' Code.EXE '); page.get_by_role('button', name='排除此应用', exact=True).click()
        expect(page.get_by_role('list', name='不读取输入上下文的应用')).to_contain_text('code.exe')
        assert preferences(page)['appWriting']['excludedApplications'] == ['code.exe']
        field.fill('code.exe'); page.get_by_role('button', name='排除此应用', exact=True).click()
        expect(page.locator('#input-context-exclusion-error')).to_contain_text('已被排除')
        page.get_by_role('button', name='取消排除VS Code', exact=True).click()
        expect(page.get_by_role('list', name='不读取输入上下文的应用')).to_have_count(0)
        expect(page.locator('#input-context-exclusion-error')).to_be_empty()
        return {'programKeyValidated': True, 'exclusionAddRemove': True}
    case('03-context-exclusions-narrow', exclusions, 760)

    def override(page):
        settings(page)
        page.get_by_role('combobox', name='选择应用', exact=True).select_option('chrome.exe')
        page.get_by_role('combobox', name='新应用的表达场景', exact=True).select_option('email')
        page.get_by_role('button', name='添加偏好', exact=True).click()
        expect(page.get_by_role('combobox', name='Chrome的表达场景', exact=True)).to_have_value('email')
        page.get_by_role('switch', name='输入位置感知', exact=True).click()
        page.get_by_role('switch', name='按应用调整写法', exact=True).click()
        saved = preferences(page)['appWriting']
        assert saved['enabled'] is False and saved['inputContextEnabled'] is True
        assert saved['overrides'] == [{'application': 'chrome.exe', 'scene': 'email'}]
        return {'emailOverride': True, 'contextAndAppMatchingIndependent': True}
    case('04-app-override-preserved', override)

    def legacy(page):
        settings(page)
        choices = page.get_by_role('combobox', name='新口述默认指令')
        expect(choices).to_contain_text('轻整理')
        before = page.evaluate('JSON.stringify(window.__speakmodeQA.fixture.details[0])')
        choices.click()
        page.get_by_role('option', name='智能整理', exact=True).click()
        expect(choices).to_contain_text('智能整理')
        choices.click()
        expect(page.get_by_role('option', name='轻整理')).to_have_count(0)
        page.keyboard.press('Escape')
        assert page.evaluate('JSON.stringify(window.__speakmodeQA.fixture.details[0])') == before
        return {'legacyDefaultKeptUntilUserChange': True, 'historyUnchanged': True}
    case('05-legacy-mode-compatibility', legacy, legacy=True)

    def custom(page):
        library(page)
        page.get_by_role('button', name='预览写成邮件', exact=True).click()
        original = page.locator('.mode-example-source p').inner_text()
        page.get_by_role('button', name='以此新建', exact=True).click()
        expect(page.get_by_role('heading', name='新建自定义指令', exact=True)).to_be_visible()
        expect(page.locator('#mode-sample')).to_have_value(original)
        page.get_by_role('textbox', name='名称', exact=True).fill('项目进展邮件')
        rules = page.get_by_role('textbox', name='整理要求', exact=True).input_value()
        assert '邮件正文' in rules
        expect(page.get_by_role('radio', name='自然段', exact=True)).to_be_checked()
        page.get_by_role('button', name='返回快捷指令', exact=True).click()
        page.get_by_role('button', name='继续编辑', exact=True).click()
        page.get_by_role('button', name='保存指令', exact=True).click()
        expect(page.get_by_role('heading', name='快捷指令', exact=True)).to_be_visible()
        payload = qa.calls(page, 'mode.save')[-1]['payload']['draft']
        assert payload['baseMode'] == 'light' and payload['name'] == '项目进展邮件'
        assert payload['rules'] == rules and not qa.calls(page, 'mode.setDefault')
        return {'savedTemplateRules': True, 'sampleCarriedOver': True, 'unsavedGuard': True}
    case('06-custom-command-creation', custom)

    def history(page):
        page.get_by_role('button', name='查看与调整', exact=True).click()
        page.get_by_role('button', name='快捷改写', exact=True).click()
        page.get_by_role('radiogroup', name='本条改写指令').get_by_role('radio', name='写成邮件', exact=False).click()
        expect(page.get_by_role('combobox', name='本条成稿语言', exact=True)).to_be_visible()
        page.get_by_role('button', name='生成候选', exact=True).click()
        expect(page.get_by_role('heading', name='新候选', exact=True)).to_be_visible()
        assert qa.calls(page, 'history.rewrite')[-1]['payload']['modeId'] == 'email'
        assert not qa.calls(page, 'revision.adopt')
        return {'historyUsesSceneId': True, 'confirmationFlowRetained': True, 'noAutoAdopt': True}
    case('07-history-scene-candidate', history)

    def recorder_choice(page):
        expect(page.get_by_text('正在聆听', exact=True)).to_be_visible()
        menu = page.get_by_role('menu', name='选择本次指令', exact=True)
        expect(menu).to_have_count(0)
        page.evaluate('window.__speakmodeQA.openTray(7)')
        expect(menu).to_be_visible()
        expect(menu.get_by_role('menuitemradio')).to_have_count(5)
        expect(menu.get_by_role('menuitemradio', name='智能整理')).to_be_checked()
        menu.get_by_role('menuitemradio', name='写成邮件', exact=True).click()
        expect(menu).to_have_count(0)
        payload = qa.calls(page, 'session.selectMode')[-1]['payload']
        assert payload['modeId'] == 'email' and payload['expectedGeneration'] == 7 and payload['revision'] == 1
        assert preferences(page)['defaultModeId'] == 'auto' and not qa.calls(page, 'mode.setDefault')
        page.evaluate('window.__speakmodeQA.openTray(7)')
        expect(menu.get_by_role('menuitemradio', name='写成邮件')).to_be_checked()
        return {'menuTriggeredByTray': True, 'sessionIdentityPreserved': True, 'defaultUnchanged': True}
    case('08-recorder-tray-selection', recorder_choice, 440, 420, recorder=True)

    def status(page):
        expect(page.get_by_text('正在聆听', exact=True)).to_be_visible()
        page.evaluate('window.__speakmodeQA.openTray(7)')
        menu = page.get_by_role('menu', name='选择本次指令')
        expect(menu).to_be_visible()
        page.evaluate("window.__speakmodeQA.emitSession({state:'rewriting',writingScene:'email'})")
        expect(page.get_by_text('正在整理', exact=True)).to_be_visible()
        expect(menu).to_have_count(0)
        page.evaluate("window.__speakmodeQA.emitSession({state:'ready',rewriteFallback:'meaningRisk',workerReleased:true,writingScene:null})")
        expect(page.get_by_text('识别原文已保留', exact=True)).to_be_visible()
        expect(menu).to_have_count(0)
        assert not qa.calls(page, 'session.selectMode')
        return {'menuClosedOnStop': True, 'fallbackPreservesOriginal': True}
    case('09-recorder-stop-clears-menu', status, 440, 420, recorder=True)

    def reference(page):
        page.get_by_role('button', name='查看与调整', exact=True).click()
        page.get_by_role('button', name='版本与操作', exact=True).click()
        expect(page.locator('.history-writing-reference')).to_have_text('成稿参考：文档写作 · 英文成稿 · 已参考输入位置')
        expect(page.locator('.history-tools .mode-badge')).to_have_text('智能整理')
        page.screenshot(path=str(args.out/'10-history-writing-reference-available.png'))
        page.evaluate("window.__speakmodeQA.fixture.details[0].output.rewriteFallback='meaningRisk';window.__speakmodeQA.advance()")
        expect(page.locator('.history-writing-reference')).to_have_count(0)
        expect(page.locator('.history-tools .mode-badge')).to_contain_text('识别稿')
        return {'receiptMetadataDisplayed': True, 'fallbackDoesNotClaimContext': True}
    case('10-history-writing-reference', reference)

    def existing_name(page):
        library(page)
        page.locator('.personal-mode-row').get_by_role('button', name='编辑', exact=True).click()
        name = page.get_by_role('textbox', name='名称', exact=True)
        expect(name).to_have_value('邮件沟通')
        name.fill('技术沟通')
        page.get_by_role('button', name='保存指令', exact=True).click()
        expect(page.locator('#mode-name-error')).to_contain_text('同名指令')
        assert not qa.calls(page, 'mode.save')
        name.fill(' 邮件沟通 ')
        page.get_by_role('textbox', name='整理要求', exact=True).fill('按请求与待确认事项组织邮件，不补写收件人。')
        page.get_by_role('button', name='保存指令', exact=True).click()
        expect(page.get_by_role('heading', name='快捷指令', exact=True)).to_be_visible()
        saved = qa.calls(page, 'mode.save')[-1]['payload']['draft']
        assert saved['id'] == 'synthetic-custom' and saved['expectedRevision'] == 3
        assert saved['name'] == '邮件沟通' and saved['baseMode'] == 'structure'
        assert saved['rules'] == '按请求与待确认事项组织邮件，不补写收件人。'
        page.get_by_role('button', name='新建自定义指令', exact=True).click()
        name = page.get_by_role('textbox', name='名称', exact=True)
        for duplicate in ['邮件沟通', '技术沟通', '智能整理', '写成邮件', '列成清单', '给 AI 的任务']:
            name.fill(duplicate)
            page.get_by_role('button', name='保存指令', exact=True).click()
            expect(page.locator('#mode-name-error')).to_contain_text('同名指令')
        assert len(qa.calls(page, 'mode.save')) == 1
        return {'existingNameAndIdPreserved': True, 'renamedBuiltinCollisionBlocked': True, 'newBuiltinAndPersonalDuplicatesBlocked': True}
    case('11-existing-personal-scene-name', existing_name, personal_collision=True)

    def explicit_layout(page):
        original_history = page.evaluate('JSON.stringify(window.__speakmodeQA.fixture.details)')
        library(page)
        page.get_by_role('button', name='新建自定义指令', exact=True).click()
        page.get_by_role('textbox', name='名称', exact=True).fill('中英技术记录')
        rules = page.get_by_role('textbox', name='整理要求', exact=True)
        old_template = rules.input_value()
        own_rules = '保留 API 和中文解释。\n不添加收件人。'
        rules.fill(old_template + '\n' + own_rules)
        sample = page.locator('#mode-sample')
        spoken = 'The API is ready，呃，延迟还没确认。请把这些要求分点发给小陈。'
        sample.fill(spoken)
        expect(page.locator('#mode-instruction-boundary')).to_contain_text('作为正文保留')
        choices = page.get_by_role('group', name='写入排版要求', exact=True)
        points = choices.get_by_role('button', name='独立约束分点', exact=True)
        paragraphs = choices.get_by_role('button', name='自然段', exact=True)
        points.click()
        expect(page.get_by_role('radio', name='主题分点', exact=True)).to_be_checked()
        point_rules = rules.input_value()
        assert '彼此独立的约束或步骤' in point_rules and point_rules.endswith(own_rules)
        assert old_template not in point_rules
        points.click()
        expect(rules).to_have_value(point_rules)
        paragraphs.click()
        paragraph_rules = rules.input_value()
        assert '真实话题变化处换段' in paragraph_rules and paragraph_rules.endswith(own_rules)
        assert '彼此独立的约束或步骤' not in paragraph_rules
        expect(page.get_by_role('radio', name='自然段', exact=True)).to_be_checked()
        paragraphs.click()
        expect(rules).to_have_value(paragraph_rules)
        page.get_by_role('radio', name='主题分点', exact=True).check()
        expect(rules).to_have_value(point_rules)
        rules.fill('保留' * 2000)
        expect(points).to_be_disabled()
        expect(paragraphs).to_be_disabled()
        rules.fill(point_rules)
        expect(sample).to_have_value(spoken)
        page.screenshot(path=str(args.out / '12-layout-editor.png'), full_page=True)
        page.get_by_role('button', name='保存指令', exact=True).click()
        expect(page.get_by_role('heading', name='快捷指令', exact=True)).to_be_visible()
        saved = qa.calls(page, 'mode.save')[-1]['payload']['draft']
        assert saved['baseMode'] == 'structure' and saved['rules'] == point_rules
        assert spoken not in saved['rules']
        assert page.evaluate('JSON.stringify(window.__speakmodeQA.fixture.details)') == original_history
        assert not qa.calls(page, 'history.rewrite') and not qa.calls(page, 'revision.adopt')
        return {'mutuallyExclusiveTemplates': True, 'idempotentSwitching': True, 'userRulesPreserved': True,
                'baseAndTemplateStayAligned': True, 'limitRespected': True, 'spokenRequestsRemainSeparate': True}
    case('12-explicit-layout-requirements', explicit_layout, width=760)


if __name__ == '__main__':
    qa.run = run
    code = qa.main()
    import sys
    receipt_path = Path(sys.argv[sys.argv.index('--out') + 1]) / 'receipt.json'
    receipt = json.loads(receipt_path.read_text(encoding='utf-8'))
    receipt['scope'] = __doc__
    receipt['sharedHarnessSha256'] = receipt['scriptSha256']
    receipt['scriptSha256'] = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    receipt_path.write_text(json.dumps(receipt, ensure_ascii=False, indent=2), encoding='utf-8')
    raise SystemExit(code)
