import { AppWritingSettings } from '../components/AppWritingSettings';
import { appWritingIsDefault } from '../appWriting';
import { useLayoutEffect, useRef, useState } from 'react';
import { Button, Select, Switch } from '@radix-ui/themes';
import { ArrowRightIcon, CheckIcon, ChevronDownIcon, ChevronRightIcon, FileTextIcon, GearIcon, KeyboardIcon, LockClosedIcon, MixerHorizontalIcon, ReaderIcon, ResetIcon, UpdateIcon } from '@radix-ui/react-icons';
import type { BuiltinMode, Mode } from '../model';
import { allBuiltinModes, scenarioOptions, isBuiltinMode } from '../modes';
import { useModes } from '../hooks/useModes';
import { defaultPreferences, languageLabels, type Preferences, type RecognitionLanguage, type DeliveryMode } from '../preferences';
import { PageHeading } from '../components/ui';
import { SettingsSection, SettingRow } from '../components/SettingsControls';
import { focusSection } from '../components/focusInView';
import { CommandShortcuts } from '../components/CommandShortcuts';
import { ShortcutEditor } from '../components/ShortcutEditor';
import { ProviderSettings } from '../components/ProviderSettings';
import { UpdateSettings } from '../components/UpdateSettings';
import { locateSetting, SettingsSearch } from './SettingsSearch';
import { useDesktop } from '../services/DesktopProvider';
import { errorMessage } from '../services/bridge';
import './settings.css';

export interface SettingsPageProps {
  initialSection?: SettingsSectionId;
  defaultMode: Mode;
  onDefaultModeChange: (mode: Mode) => Promise<void>;
  preferences: Preferences;
  onPreferencesChange: (next: Preferences, captureId?: string) => Promise<void>;
  onManageModes: () => void;
  onOnboarding?: () => void;
}

const sections = [
  { id: 'recording', name: '录音与输入', short: '录音', icon: KeyboardIcon },
  { id: 'output', name: '整理与输出', short: '输出', icon: MixerHorizontalIcon },
  { id: 'general', name: '通用偏好', short: '通用', icon: GearIcon },
  { id: 'provider', name: '云端服务', short: '云端', icon: LockClosedIcon },
  { id: 'updates', name: '应用更新', short: '更新', icon: UpdateIcon },
] as const;
export type SettingsSectionId = typeof sections[number]['id'];

function jumpToSection(id: SettingsSectionId) {
  focusSection(document.getElementById(`settings-${id}`));
}

// Keep all forms mounted when switching sections, including unsaved provider fields.
function SettingsNavigation({ initialSection, providerNotice }: {
  initialSection?: SettingsSectionId;
  providerNotice: string;
}) {
  const navigation = useRef<HTMLElement>(null);
  const [current, setCurrent] = useState<SettingsSectionId>(initialSection ?? 'recording');
  useLayoutEffect(() => {
    const nav = navigation.current;
    const main = nav?.closest('main');
    if (!nav || !main) return;
    const targets = sections.map(({ id }) => ({ id, element: document.getElementById(`settings-${id}`) }));
    if (initialSection) jumpToSection(initialSection);
    const sync = () => {
      // The index moves from beside the forms to above them on narrow windows.
      const top = main.getBoundingClientRect().top + parseFloat(getComputedStyle(main).scrollPaddingTop);
      // On tall displays several headings can share the same final scroll position.
      if (main.scrollTop + main.clientHeight >= main.scrollHeight - 1) {
        const active = document.activeElement;
        const bounds = active?.getBoundingClientRect();
        const focused = active && bounds && bounds.top >= top - 1 && bounds.bottom <= main.getBoundingClientRect().bottom + 1
          ? targets.find(({ element }) => element?.contains(active))
          : undefined;
        setCurrent(focused?.id ?? 'updates');
        return;
      }
      const active = targets.filter(({ element }) => element && element.getBoundingClientRect().top <= top + 24).at(-1);
      setCurrent(active?.id ?? 'recording');
    };
    const observer = new ResizeObserver(sync);
    observer.observe(main);
    for (const { element } of targets) if (element) observer.observe(element);
    main.addEventListener('scroll', sync, { passive: true });
    main.addEventListener('focusin', sync);
    sync();
    return () => {
      main.removeEventListener('scroll', sync);
      main.removeEventListener('focusin', sync);
      observer.disconnect();
    };
  }, [initialSection]);

  return <nav className="settings-navigation" aria-label="设置分类" ref={navigation}>
    {sections.map(({ id, name, short, icon: Icon }) => <button key={id} type="button" aria-label={name}
      aria-controls={`settings-${id}`} aria-current={current === id ? 'location' : undefined}
      aria-description={id === 'provider' ? providerNotice || undefined : undefined}
      onClick={() => jumpToSection(id)}>
      <Icon aria-hidden="true" /><span className="settings-navigation-full">{name}</span><span className="settings-navigation-short">{short}</span>
      {id === 'provider' && providerNotice && <span className="settings-navigation-notice" title={providerNotice} aria-hidden="true">{providerNotice}</span>}
    </button>)}
  </nav>;
}

const modeDescriptions = Object.fromEntries(allBuiltinModes.map(mode=>[mode.id,mode.detail])) as Record<BuiltinMode,string>;

function DictationSummary({ mode, preferences }: { mode: string; preferences: Preferences }) {
  const links = [
    ['settings-default-mode', '默认指令', mode],
    ['draft-output-language', '成稿语言', preferences.appWriting.outputLanguage === 'english' ? '英文成稿' : '跟随口述'],
    ['delivery-mode', '成稿交付', preferences.delivery === 'insert' ? '直接插入' : '先预览'],
    ['keep-history', '口述记录', preferences.keepHistory ? '保留' : '不保留'],
  ];
  return <div className="settings-summary">
    <h2>口述偏好
      <svg width="50" height="28" viewBox="0 0 50 28" aria-hidden="true">
        <path d="M3 13v2m5-5v8m5-12v16m5-19v22m5-16v10m5-7v4m5-9v14m5-12v10m5-8v6m5-4v2"
          stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
      </svg>
    </h2>
    {links.map(([id, name, value]) => <button key={id} type="button" aria-controls={id}
      aria-label={`定位${name}，当前为${value}`} onClick={() => {
        const target = document.getElementById(id);
        if (target) locateSetting(target);
      }}>
      {name}<strong title={value}>{value}</strong><ChevronRightIcon aria-hidden="true" />
    </button>)}
  </div>;
}

type FeedbackTarget = keyof Preferences | 'defaultMode' | 'reset';
type SaveFeedback = { target: FeedbackTarget; state: 'saving' | 'saved' | 'error'; message: string };

function SettingFeedback({ feedback, target }: { feedback: SaveFeedback | null; target: FeedbackTarget }) {
  if (!feedback || feedback.target !== target) return null;
  return <p className={`settings-row-feedback${feedback.state === 'error' ? ' settings-error' : ''}`}
    data-setting-feedback={target} data-feedback-state={feedback.state}
    role={feedback.state === 'error' ? 'alert' : 'status'} aria-atomic="true">
    {feedback.state === 'saved' && <CheckIcon aria-hidden="true" />}{feedback.message}
  </p>;
}

function ModeExample({ mode }: { mode: BuiltinMode }) {
  return <details className="settings-example">
    <summary><span><FileTextIcon />查看整理示例</span><ChevronDownIcon /></summary>
    <div className="settings-example-content">
      <div className="settings-example-source"><span>说出的话</span><p>嗯，下周先完成访谈，然后周五之前把原型发给大家。时间还没定，先别发邀请。</p></div>
      <div className="settings-example-output"><span>{allBuiltinModes.find(command=>command.id===mode)?.name}</span>
        {mode === '给 AI 的任务' ? <p>- 任务：下周先完成访谈，再于周五前把原型发给大家。<br/>- 约束：时间还没定，先别发邀请。</p>
          : mode === '邮件沟通' ? <p>请在下周先完成访谈，随后于周五前将原型发给大家。<br/><br/>时间尚未确定，请暂缓发送邀请。</p>
          : mode === '列成清单' ? <p>- 下周先完成访谈。<br/>- 然后在周五前把原型发给大家。<br/>- 时间未定，先别发邀请。</p>
          : mode !== '结构'
          ? <p>下周先完成访谈，然后周五之前把原型发给大家。时间还没定，先别发邀请。</p>
          : <ol><li>下周先完成访谈。</li><li>周五之前把原型发给大家。</li><li>时间还没定，先别发邀请。</li></ol>}
      </div>
      <p className="settings-example-note">预置示例，未调用模型。整理方式会变化，时间未定与“先别发邀请”的意思都要保留。</p>
    </div>
  </details>;
}

export function SettingsPage({ initialSection, defaultMode, onDefaultModeChange, preferences, onPreferencesChange, onManageModes, onOnboarding }: SettingsPageProps) {
  const catalog = useModes();
  const { available, devices, devicesStatus, errors, command, refresh, provider } = useDesktop();
  const [feedback, setFeedback] = useState<SaveFeedback | null>(null);
  const [saving, setSaving] = useState(false);
  const [providerDraft, setProviderDraft] = useState({dirty:false,pending:false});
  const savingRef = useRef(false);
  const saveFocus = useRef<HTMLElement | null>(null);
  const [resetRevision, setResetRevision] = useState(0);
  const disabled = !available || saving;
  const systemDefault = '__system_default__';
  const devicesReady = devicesStatus === 'ready';
  const deviceReadError = errors.find(issue => issue.scope === 'transport' && issue.operation === 'devices')?.message;
  const realDevices = devicesReady ? devices.filter(device => device.id && device.id !== systemDefault) : [];
  const selectedDevice = realDevices.find(device => device.id === preferences.microphoneId);
  const selectedDeviceMissing = preferences.microphoneId !== null && !selectedDevice;
  const deviceHint = !available ? '设备列表仅在桌面应用中可用。'
    : devicesStatus === 'error' ? '设备列表读取失败，旧列表暂不可选。已保存的麦克风选择保持不变。'
    : !devicesReady ? '正在读取设备列表，已保存的麦克风选择保持不变。'
    : !realDevices.some(device => device.available !== false) ? '尚未取得可用设备，请检查麦克风连接和系统权限。'
    : selectedDeviceMissing || selectedDevice?.available === false ? '已选设备暂不可用，请选择其他设备或系统默认。'
    : null;

  // Disabling a focused control during a native save drops focus to the body.
  // Respect a new focus target if the user moved on while the command was pending.
  useLayoutEffect(() => {
    if (saving) return;
    const control = saveFocus.current;
    saveFocus.current = null;
    if (!control) return;
    // Enter may still dispatch a click when a local save resolves immediately.
    const frame = requestAnimationFrame(() => {
      if (control.isConnected && document.activeElement === document.body) control.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [saving]);

  async function save(target: FeedbackTarget, action: () => Promise<void>, message: string) {
    if (!available || savingRef.current) {
      const message = available ? '正在保存设置，请稍后再试。' : '请在 SpeakMode 桌面应用中修改设置。';
      if (!savingRef.current) setFeedback({ target, state: 'error', message });
      throw new Error(message);
    }
    const active = document.activeElement;
    saveFocus.current = active instanceof HTMLElement && active.matches('.settings-page :is([role="switch"], select)')
      ? active : document.querySelector('.settings-page [role="combobox"][aria-expanded="true"]');
    savingRef.current = true;
    setSaving(true);
    setFeedback({ target, state: 'saving', message: '正在保存设置…' });
    try {
      await action();
      setFeedback({ target, state: 'saved', message });
    } catch (cause) {
      setFeedback({ target, state: 'error', message: errorMessage(cause) });
      throw cause;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }

  function update<K extends keyof Preferences>(key: K, value: Preferences[K], label: string, captureId?: string) {
    return save(key, () => onPreferencesChange({ ...preferences, [key]: value }, captureId), `${label}已保存。`);
  }
  // Render errors at the originating row; the shortcut editor still receives its rejecting promise.
  function handle(promise: Promise<void>) { void promise.catch(() => {}); }
  const isDefault = defaultMode === '自动' && Object.entries(defaultPreferences).every(([key, value]) => key === 'version' || (key === 'commandShortcuts' ? Object.keys(preferences.commandShortcuts).length===0 : key === 'appWriting' ? appWritingIsDefault(preferences.appWriting) : preferences[key as keyof Preferences] === value));
  async function reset() {
    await save('reset', async () => {
      await command('preferences.reset', { expectedVersion: preferences.version });
      await refresh();
      setResetRevision(value => value + 1);
    }, '已恢复默认偏好；自定义指令、已有记录和 API Key 保持不变。');
  }

  return <div className="settings-page" aria-busy={saving}>
    <div className="settings-heading">
      <PageHeading title="设置" />
      <SettingsSearch />
      {onOnboarding && <Button className="settings-guide" disabled={disabled} onClick={onOnboarding} title="查看指令示例、测试快捷键，练习口述与列清单">
        <ReaderIcon aria-hidden="true" />打开使用引导
      </Button>}
    </div>
    <p className="settings-preview-note" id="settings-preview-scope">{available
      ? '偏好保存在本机。录音设备、语言和默认指令从下次口述起生效。'
      : '当前为只读预览，请在 SpeakMode 桌面应用中修改设置。'}</p>
    <div className="settings-aside">
      <SettingsNavigation initialSection={initialSection} providerNotice={providerDraft.pending ? '处理中' :
        providerDraft.dirty ? '未保存' : available && !provider.configured ? '待配置' : ''} />
      {available && <DictationSummary mode={catalog.label(defaultMode)} preferences={preferences} />}
    </div>
    <div className="settings-sections">
      <SettingsSection id="settings-recording" title="录音与输入" icon={<KeyboardIcon />}>
        <div className="setting-row settings-shortcut-row">
          <div className="setting-row-copy"><h3>录音快捷键</h3><p>按一次开始，再按一次结束。</p></div>
          <ShortcutEditor key={resetRevision} value={preferences.shortcut} disabled={disabled} onChange={(value, captureId) => update('shortcut', value, '录音快捷键', captureId)} />
          {feedback?.state === 'saving' && <SettingFeedback feedback={feedback} target="shortcut" />}
        </div>
        <SettingRow title="指令快捷键" description="按组合键直接开始口述，再按一次结束。只对本次生效。请选择与其他应用不冲突的组合键。"
          htmlFor="command-binding-mode" feedback={<SettingFeedback feedback={feedback} target="commandShortcuts" />}>
          <CommandShortcuts disabled={disabled} preferences={preferences}
            onChange={bindings=>handle(update('commandShortcuts',bindings,'指令快捷键'))}/>
        </SettingRow>
        <SettingRow title="麦克风" description="系统默认会跟随 Windows 的输入设备。" htmlFor="microphone-device" feedback={<SettingFeedback feedback={feedback} target="microphoneId" />}>
          <div className="settings-delivery-control">
            <Select.Root value={preferences.microphoneId ?? systemDefault} disabled={disabled || !devicesReady}
              onValueChange={value => handle(update('microphoneId', value === systemDefault ? null : value, '麦克风（下一次口述生效）'))}>
              <Select.Trigger id="microphone-device" aria-label="麦克风" aria-describedby="microphone-device-description microphone-device-hint" variant="surface" className="settings-select" />
              <Select.Content position="popper" sideOffset={6} className="settings-device-menu">
                <Select.Item value={systemDefault}>系统默认</Select.Item>
                {selectedDeviceMissing && <Select.Item value={preferences.microphoneId!} disabled>{devicesReady ? '已选设备（当前不可用）' : '已选设备（列表待确认）'}</Select.Item>}
                {realDevices.map(device => <Select.Item key={device.id} value={device.id} disabled={device.available === false}>
                  {device.name}{device.isDefault ? '（默认）' : ''}{device.available === false ? '（不可用）' : ''}
                </Select.Item>)}
              </Select.Content>
            </Select.Root>
            <p id="microphone-device-hint" className="settings-control-hint">{deviceHint}</p>
            {devicesStatus === 'error' && <div className="settings-device-recovery"><p className="settings-error" role="alert">{deviceReadError ?? '无法读取设备列表。'}</p><Button size="2" variant="soft" color="gray" disabled={disabled} onClick={() => void refresh()}>重新读取设备</Button></div>}
          </div>
        </SettingRow>
        <SettingRow title="轻语增强" description="适合在安静环境中轻声说话，下次录音生效。" htmlFor="soft-voice-enabled" feedback={<SettingFeedback feedback={feedback} target="softVoiceEnabled" />}>
          <Switch id="soft-voice-enabled" aria-describedby="soft-voice-enabled-description settings-preview-scope" disabled={disabled} checked={preferences.softVoiceEnabled} onCheckedChange={value => handle(update('softVoiceEnabled', value, '轻语增强（下一次口述生效）'))} />
        </SettingRow>
        <SettingRow title="实时字幕" description="录音时显示字幕。关闭后仍会识别并生成结果。" htmlFor="recorder-captions-enabled" feedback={<SettingFeedback feedback={feedback} target="recorderCaptionsEnabled" />}>
          <Switch id="recorder-captions-enabled" aria-describedby="recorder-captions-enabled-description" disabled={disabled} checked={preferences.recorderCaptionsEnabled} onCheckedChange={value => handle(update('recorderCaptionsEnabled', value, '实时字幕'))} />
        </SettingRow>
        <SettingRow title="识别语言" description="中英文交替口述时，建议使用自动检测。" htmlFor="recognition-language" feedback={<SettingFeedback feedback={feedback} target="language" />}>
          <Select.Root value={preferences.language} disabled={disabled} onValueChange={value => handle(update('language', value as RecognitionLanguage, '识别语言（下一次口述生效）'))}>
            <Select.Trigger id="recognition-language" aria-label="识别语言" aria-describedby="recognition-language-description settings-preview-scope" variant="surface" className="settings-select" />
            <Select.Content position="popper" sideOffset={6}>
              {Object.entries(languageLabels).map(([value, label]) => <Select.Item key={value} value={value}>{label}</Select.Item>)}
            </Select.Content>
          </Select.Root>
        </SettingRow>
      </SettingsSection>

      <SettingsSection id="settings-output" title="整理与输出" icon={<MixerHorizontalIcon />}>
        <SettingRow title="默认指令" description="一般使用智能整理。选定其他指令后，常规快捷键将一直使用该指令。" htmlFor="settings-default-mode"
          action={<Button variant="ghost" size="2" onClick={onManageModes}>管理指令<ArrowRightIcon /></Button>}
          feedback={<SettingFeedback feedback={feedback} target="defaultMode" />}>
          <div className="settings-mode-control">
            <Select.Root value={defaultMode} disabled={disabled}
              onValueChange={value => handle(save('defaultMode', () => onDefaultModeChange(value as Mode), `默认指令已保存为${catalog.label(value as Mode)}，下一次口述生效。`))}>
              <Select.Trigger id="settings-default-mode" aria-label="新口述默认指令" aria-describedby="settings-default-mode-description settings-mode-hint" variant="surface" className="settings-select settings-mode-select" />
              <Select.Content position="popper" sideOffset={6} className="settings-mode-menu">
                <Select.Group><Select.Label>内置指令</Select.Label>{scenarioOptions(defaultMode,[]).map(mode => <Select.Item key={mode.id} value={mode.id}>{mode.name}</Select.Item>)}</Select.Group>
                {catalog.modes.length > 0 && <><Select.Separator /><Select.Group><Select.Label>自定义指令</Select.Label>{catalog.modes.map(mode => <Select.Item key={mode.id} value={mode.id}><span className="settings-mode-option-label">{mode.name}</span></Select.Item>)}</Select.Group></>}
              </Select.Content>
            </Select.Root>
            <p id="settings-mode-hint" className="settings-control-hint settings-mode-description">{isBuiltinMode(defaultMode) ? modeDescriptions[defaultMode] : catalog.findMode(defaultMode)?.instructions}</p>
          </div>
        </SettingRow>
        {isBuiltinMode(defaultMode) && <ModeExample mode={defaultMode} />}
        <SettingRow title="成稿交付" description="选择结束口述后如何使用整理结果。下一次口述生效。" htmlFor="delivery-mode" feedback={<SettingFeedback feedback={feedback} target="delivery" />}>
          <div className="settings-delivery-control">
            <Select.Root value={preferences.delivery} disabled={disabled} onValueChange={value => handle(update('delivery', value as DeliveryMode, '成稿交付方式（下一次口述生效）'))}>
              <Select.Trigger id="delivery-mode" aria-label="成稿交付方式" aria-describedby="delivery-mode-description delivery-mode-hint settings-preview-scope" variant="surface" className="settings-select" />
              <Select.Content position="popper" sideOffset={6}>
                <Select.Item value="insert">直接插入</Select.Item>
                <Select.Item value="preview">先预览</Select.Item>
              </Select.Content>
            </Select.Root>
            <p className="settings-control-hint" id="delivery-mode-hint">{preferences.delivery === 'insert' ? '写入结束口述时的输入位置；无法确认时保留成稿供复制。' : '先查看结果，确认后再手动复制。'}</p>
          </div>
        </SettingRow>
        <AppWritingSettings key={resetRevision} value={preferences.appWriting} disabled={disabled}
          feedback={<SettingFeedback feedback={feedback} target="appWriting" />}
          onChange={next => update('appWriting', next, '应用表达偏好（下一次口述生效）')} />
      </SettingsSection>

      <SettingsSection id="settings-general" title="通用偏好" icon={<GearIcon />}>
        <SettingRow title="保留口述记录" description="保存识别稿与整理结果，方便回看。每次开始口述时确定是否保存。" htmlFor="keep-history" feedback={<SettingFeedback feedback={feedback} target="keepHistory" />}>
          <Switch id="keep-history" aria-describedby="keep-history-description settings-preview-scope" disabled={disabled} checked={preferences.keepHistory} onCheckedChange={value => handle(update('keepHistory', value, '记录偏好（下一次口述生效）'))} />
        </SettingRow>
        {!preferences.keepHistory && <p className="settings-inline-note">新口述仅保留临时结果与不含正文的使用统计，不写入历史。已有记录不会删除，当前已开始的口述仍按开始时的选择处理。</p>}
        <SettingRow title="开机启动" description="登录 Windows 后，在托盘中待命，不自动开始录音。" htmlFor="launch-on-startup" feedback={<SettingFeedback feedback={feedback} target="launchOnStartup" />}>
          <Switch id="launch-on-startup" aria-describedby="launch-on-startup-description settings-preview-scope" disabled={disabled} checked={preferences.launchOnStartup} onCheckedChange={value => handle(update('launchOnStartup', value, '开机启动偏好'))} />
        </SettingRow>
      </SettingsSection>
      <ProviderSettings onDraftStateChange={setProviderDraft} />
      <UpdateSettings installBlocked={saving||providerDraft.pending?'正在保存设置，请完成后再安装更新。':providerDraft.dirty?'请先保存或取消云端服务中尚未保存的修改，再安装更新。':undefined} />
    </div>
    <footer className="settings-footer">
      <div className="settings-feedback">{feedback?.target === 'reset' ? <SettingFeedback feedback={feedback} target="reset" />
        : <p>恢复默认偏好会解除指令快捷键绑定，保留自定义指令、已有记录和 API Key。</p>}</div>
      <Button variant="ghost" color="gray" disabled={disabled || isDefault} onClick={() => handle(reset())}><ResetIcon />恢复默认设置</Button>
    </footer>
  </div>;
}
