import {useCallback, useEffect, useRef, useState, type ReactNode} from 'react';
import {ArrowLeftIcon, ArrowRightIcon, CheckCircledIcon, ExitIcon, KeyboardIcon, LockClosedIcon} from '@radix-ui/react-icons';
import {useDesktop} from '../services/DesktopProvider';
import {errorMessage} from '../services/bridge';
import {MicrophoneIcon} from '../components/VoiceMark';
import {WindowChrome} from '../components/WindowChrome';
import {MacPermissions} from '../components/MacPermissions';
import {ProviderSettings} from '../components/ProviderSettings';
import {ShortcutEditor} from '../components/ShortcutEditor';
import {shortcutCanonical, shortcutLabel} from '../preferences';
import {onboardingSteps, type OnboardingState, type OnboardingStep} from './types';
import {usePractice} from './usePractice';
import {FinishStage, Keycap, ShortcutStage, WelcomeStage} from './GuideStages';
import {PracticeStage, practiceResult} from './PracticeStage';
import '../pages/settings.css';
import './onboarding.css';

const copy: Record<OnboardingStep,{eyebrow:string;title:ReactNode;description:string}> = {
  welcome:{eyebrow:'欢迎使用 SpeakMode',title:<>自然地说，<br/><span>写成你想要的样子。</span></>,description:'按一下开始说话，再按一次整理成稿。\n试试把同一段话写成清单、邮件或 AI 任务。'},
  setup:{eyebrow:'麦克风与云服务',title:<>选好麦克风，<br/><span>连接语音和文字服务。</span></>,description:'语音识别负责听写，文字整理负责成稿。\n两项服务可以使用同一家供应商，也可以分开设置。'},
  shortcut:{eyebrow:'快捷键测试',title:<>按一下，<br/><span>试试录音快捷键。</span></>,description:'这里只检测按键，不会录音。\n下一步用这个键开始和结束口述。'},
  chat:{eyebrow:'口述练习 · 智能整理',title:<>可以停顿，<br/><span>也可以改口。</span></>,description:'照着下面说，或换成自己的话。\n说完再按一次快捷键，看看改口的地方怎么写。'},
  document:{eyebrow:'可选练习 · 列成清单',title:<>说几件事，<br/><span>列成一张清单。</span></>,description:'说出几件要做的事，带上先后顺序和条件。\n这次会用「列成清单」整理，不会更改日常设置。'},
  ready:{eyebrow:'练习结束',title:<>点进输入框，<br/><span>试着说一句。</span></>,description:'点击「开始使用」退出练习，再打开常用的聊天、邮件或文档应用。'},
};

const scripts = {
  chat: {
    zh:'小林，明天下午三点，嗯，改成四点开会吧。方便的话，把会议链接发给我。',
    en:'Hi Alex, let’s meet tomorrow at three, uh, actually four. Could you send me the meeting link?',
  },
  document: {
    zh:'先测一下登录，再检查支付。周五前把结果发给小林，测试没通过就先别上线。',
    en:'Test login first, then check payments. Send Alex the results by Friday. Don’t launch if any tests fail.',
  },
};

export function OnboardingFlow({state}:{state:OnboardingState}) {
  const desktop = useDesktop();
  const {step, completedLessons, version:expectedVersion} = state.progress;
  const index = onboardingSteps.indexOf(step === 'document' ? 'chat' : step);
  const lesson = step === 'chat' || step === 'document' ? step : null;
  const practiced = completedLessons.includes('chat');
  const extra = completedLessons.includes('document');
  const previous = step === 'document' ? 'chat' : step === 'ready' && extra ? 'document' : onboardingSteps[index - 1];
  const practice = usePractice(lesson);
  const {output, original, recovered, fallback} = practiceResult(practice);
  const source = practice.detail?.source.items.map(item => item.text).join('\n') ?? '';
  const [error, setError] = useState('');
  const [pending, setPending] = useState(false);
  const [capturing, setCapturing] = useState(false);
  const [manualReduced, setManualReduced] = useState(false);
  const [setupDraft, setSetupDraft] = useState({dirty:false,pending:false});
  const instructions = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const operation = useRef(false);
  const mounted = useRef(true);
  const instant = useRef(true);
  const [noEnter, setNoEnter] = useState(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => { setNoEnter(instant.current); instructions.current?.scrollTo(0,0); heading.current?.focus({preventScroll:true}); setError(''); }, [step]);
  const onDraftStateChange = useCallback((value:{dirty:boolean;pending:boolean}) => setSetupDraft(value), []);
  const busy = pending || practice.pending || practice.loading || practice.busy || (step === 'setup' && setupDraft.pending);
  const unsaved = (step === 'setup' && setupDraft.dirty) || (step === 'shortcut' && capturing);
  const device = desktop.devices.find(value => value.id === desktop.preferences.microphoneId);
  const deviceReady = desktop.devicesStatus === 'ready' && desktop.devices.some(value => value.available !== false)
    && (!desktop.preferences.microphoneId || !!device && device.available !== false);
  const canSetupContinue = desktop.provider.configured && deviceReady && !unsaved;
  const tested = state.shortcutPresses > 0;
  const serviceError = [...new Set(desktop.errors.filter(issue => issue.message !== practice.session?.error && issue.message !== practice.error).map(issue => issue.message))].join('；');
  const label = copy[step];

  async function run(action:()=>Promise<unknown>) {
    if (operation.current) return;
    operation.current = true; setPending(true); setError('');
    try { await action(); await desktop.refresh(); }
    catch (e) { if (mounted.current) setError(errorMessage(e)); }
    finally { operation.current = false; if (mounted.current) setPending(false); }
  }
  function move(next:OnboardingStep, immediate:boolean) {
    instant.current = immediate; setNoEnter(immediate);
    void run(() => desktop.command('onboarding.step',{step:next,expectedVersion}));
  }
  function continueLesson(nextStep:'document'|'ready', immediate:boolean) {
    if (!output) {
      if (practiced) move(nextStep, immediate);
      return;
    }
    instant.current = immediate; setNoEnter(immediate);
    void run(() => desktop.command('onboarding.acceptLesson', {
      sessionId:practice.id, expectedGeneration:practice.generation, expectedVersion, nextStep,
      ...(fallback ? {acceptedFallbackRevisionId:output.id} : {}),
    }));
  }
  function finish() { void run(() => desktop.command('onboarding.finish',{expectedVersion})); }

  const needsFirst = step === 'document' && !practiced;
  const resume = lesson === 'chat' && practiced && !output && !practice.session;
  const canAccept = !!output || resume;
  const {provider, rewriteProvider, region} = desktop.provider.config;
  const needsRegion = (provider === 'aliyun' || rewriteProvider === 'aliyun') && !region;
  const setupHint = unsaved ? '请先保存或清空未保存的配置。'
    : desktop.devicesStatus === 'loading' ? '正在读取麦克风…'
    : !deviceReady ? '请连接麦克风，或选择可用的设备。'
    : needsRegion ? '先选择账号地域并保存服务配置，再填写 API Key。'
    : !desktop.provider.configured ? '请填写服务对应的 API Key 并保存。'
    : '配置已保存，实际连接将在口述时验证。';
  const hint = step === 'setup' ? setupHint : step === 'ready' ? '练习不会更改你的日常输入方式。'
    : step === 'welcome' ? '示例可直接试用，真实口述需要自备 API Key。'
    : step === 'shortcut' && capturing ? '请先确认新快捷键或取消更改。'
    : step === 'shortcut' ? tested ? '已收到按键，可以开始口述练习。' : '也可以跳过测试，用屏幕上的按钮练习。'
    : needsFirst ? '请先完成一次智能整理练习。'
    : original ? '确认后会以本次识别原文完成练习。'
    : recovered ? '请先核对保留的整理结果。'
    : lesson === 'document' ? '这次练习可跳过，已完成的进度会保留。'
    : resume ? '之前已完成口述，可以直接继续或再说一次。'
    : output ? '一次口述即可完成引导，也可以再试一条指令。'
    : practice.recording ? '说完再按一次快捷键，或点击「结束录音」。'
    : practice.busy || practice.loading ? '请稍候，结果会显示在练习区。' : '完成一次口述就可以继续。';
  return <div data-step={step} className={`ob-window${manualReduced ? ' ob-reduced' : ''}${noEnter ? ' ob-transition-instant' : ''}`}>
    <WindowChrome available={desktop.available}/>
    <div className="ob-progress" role="progressbar" aria-label="使用引导进度" aria-valuemin={1} aria-valuemax={onboardingSteps.length} aria-valuenow={index + 1}
      aria-valuetext={`第 ${index + 1} 步，共 ${onboardingSteps.length} 步，${label.eyebrow}`}>
      {onboardingSteps.map((key, position) => <span key={key} data-complete={position <= index} />)}
    </div>
    <div className="ob-body">
      <section className="ob-guide" aria-labelledby="ob-heading">
        <div className="ob-top"><button type="button" className={`ob-quiet${!previous ? ' ob-hidden' : ''}`} disabled={busy || unsaved || !previous} onClick={event => previous && move(previous,event.detail === 0)}><ArrowLeftIcon/>返回</button><span className="ob-count">{String(index + 1).padStart(2,'0')} <span>/ {String(onboardingSteps.length).padStart(2,'0')}</span></span></div>
        <div className="ob-instructions" ref={instructions}>
        <div key={step} className={`ob-copy${step === 'shortcut' && capturing ? ' ob-editing-shortcut' : ''}${noEnter ? ' ob-instant' : ''}`}>
          <span className="ob-eyebrow">{label.eyebrow}</span>
          <h1 ref={heading} id="ob-heading" tabIndex={-1}>{step === 'shortcut' && capturing ? '更改录音快捷键' : output
            ? original ? <>已保留原文，<br/><span>可以重试整理。</span></> : <>对照原文，<br/><span>核对一下结果。</span></>
            : label.title}</h1>
          <p className="ob-description">{output
            ? original ? '不用重新录音。你也可以核对识别原文后直接继续。'
              : '如果听错了，可以再说一次。满意后可以复制结果，或直接完成练习。'
            : label.description}</p>
          {step === 'welcome' && <div className="ob-promises">
            <span><KeyboardIcon/>测试快捷键</span><span><MicrophoneIcon/>口述一次</span><span><CheckCircledIcon/>核对结果</span>
          </div>}
          {step === 'setup' && <div className="ob-setup-notes">
            <p><LockClosedIcon/>API Key 仅保存在系统凭据保管库。</p>
            <p>录音会发送给识别服务，识别文字会发送给整理服务。练习不读取其他应用的输入框内容。</p>
            <p>练习计入口述统计。{desktop.preferences.keepHistory ? '文字会保存到历史记录。' : '历史保存已关闭，文字仅临时保留。'}</p>
          </div>}
          {step === 'shortcut' && <div className="ob-shortcut-config">
            <ShortcutEditor value={shortcutLabel(desktop.preferences.shortcut)} disabled={busy} onCaptureChange={setCapturing} onChange={async (value,captureId) => {
              await desktop.command('preferences.update',{patch:{shortcut:shortcutCanonical(value)},expectedVersion:desktop.preferences.version,captureId});
              await desktop.refresh();
            }}/>
            <p>按键没有反应或用着不顺手，可以在这里更换。</p>
          </div>}
          {lesson && <>
            {(!output || !original) && <div className="ob-source" key={output?.id ?? 'script'}>
              <p><MicrophoneIcon aria-hidden="true"/>{output ? '识别原文' : '可以这样说'}</p>
              <blockquote>{output ? source : scripts[lesson][desktop.preferences.language === 'en' ? 'en' : 'zh']}</blockquote>
            </div>}
            <p className="ob-lesson-note">练习不会自动写入其他应用。</p>
          </>}
          {step === 'ready' && <ol className="ob-next">
            <li>把光标放进要写字的位置。</li>
            <li>按 <Keycap value={desktop.preferences.shortcut}/> 说话，再按一次结束。</li>
            <li>想换写法，在首页「最近一次口述」里选择快捷指令。</li>
          </ol>}
        </div>
        </div>
        <div className="ob-bottom">
          {(error || practice.error) && <p className="ob-error" role="alert">{error || practice.error}</p>}
          {serviceError && <p className="ob-error" role="alert">{serviceError}<button type="button" className="ob-link" onClick={() => void desktop.refresh()}>重新读取状态</button></p>}
          {desktop.status === 'error' && <p className="ob-error" role="alert">桌面状态读取失败。<button type="button" className="ob-link" onClick={() => void desktop.refresh()}>重新读取</button></p>}
          <div className="ob-actions">
            {step === 'welcome' && <button className="ob-primary" disabled={busy} onClick={event => move('setup',event.detail === 0)}>开始设置<ArrowRightIcon/></button>}
            {step === 'setup' && <button className="ob-primary" disabled={busy || !canSetupContinue} onClick={event => move('shortcut',event.detail === 0)}>测试快捷键<ArrowRightIcon/></button>}
            {step === 'shortcut' && <button className="ob-primary" disabled={busy || capturing} onClick={event => move('chat',event.detail === 0)}>{tested ? '开始口述练习' : '先用按钮练习'}<ArrowRightIcon/></button>}
            {lesson && (needsFirst
              ? <button className="ob-primary" disabled={busy} onClick={event => move('chat',event.detail === 0)}>去练习智能整理<ArrowRightIcon/></button>
              : <>
                <button className="ob-primary" disabled={busy || !canAccept} onClick={event => continueLesson('ready',event.detail === 0)}>
                  {original ? '确认原文并完成' : recovered ? '确认结果并完成' : '完成练习'}<ArrowRightIcon/>
                </button>
                {lesson === 'chat' && canAccept && <button className="ob-optional" disabled={busy} onClick={event => continueLesson('document',event.detail === 0)}>
                  {fallback ? '确认并试试列清单' : '再试「列成清单」'}
                </button>}
                {lesson === 'document' && <button className="ob-quiet ob-skip-lesson" disabled={busy} onClick={event => move('ready',event.detail === 0)}>跳过这次练习</button>}
              </>)}
            {step === 'ready' && <button className="ob-primary" disabled={busy} onClick={finish}>开始使用<ArrowRightIcon/></button>}
          </div>
          <p className="ob-action-hint" role="status">{pending ? '正在保存…' : hint}</p>
        </div>
      </section>
      <section className="ob-stage" aria-label="互动练习区">
        <button type="button" className="ob-quiet ob-exit" disabled={busy || unsaved} onClick={() => void run(() => desktop.command('onboarding.dismiss',{expectedVersion}))}><ExitIcon/>稍后继续</button>
        <div key={step} className={`ob-stage-card${step === 'setup' ? ' ob-stage-card-setup' : ''}`}>
          {step === 'welcome' && <WelcomeStage/>}
          {step === 'setup' && <div className="ob-setup-card">
            <div className="ob-card-heading"><MicrophoneIcon/><span>{canSetupContinue ? '设备与服务已设置' : '检查录音设置'}</span><span className="ob-badge">本机设置</span></div>
            <div className="ob-setup-scroll">
              <MacPermissions/>
              <label className="ob-field" htmlFor="ob-microphone">录音麦克风
                <select id="ob-microphone" value={desktop.preferences.microphoneId ?? ''} disabled={pending || desktop.devicesStatus !== 'ready'}
                  onChange={event => {
                    const microphoneId = event.target.value || null;
                    void run(() => desktop.command('preferences.update',{patch:{microphoneId},expectedVersion:desktop.preferences.version}));
                  }}>
                  <option value="">系统默认麦克风</option>
                  {desktop.preferences.microphoneId && !device && <option value={desktop.preferences.microphoneId} disabled>已保存的设备（当前不可用）</option>}
                  {desktop.devices.map(value => <option key={value.id} value={value.id} disabled={value.available === false}>
                    {value.name}{value.available === false ? '（不可用）' : ''}
                  </option>)}
                </select>
              </label>
              <div className="ob-device-status">
                <span role="status">{desktop.devicesStatus === 'loading' ? '正在读取麦克风…' : deviceReady ? '已找到录音设备。'
                  : desktop.preferences.microphoneId && desktop.devices.some(item => item.available !== false) ? '所选麦克风不可用，请切换设备。'
                  : '没有可用麦克风，请检查设备连接与系统权限。'}</span>
                <button type="button" className="ob-link" disabled={pending} onClick={() => void desktop.refresh()}>刷新设备</button>
              </div>
              <details className="ob-provider" open={!desktop.provider.configured || undefined}>
                <summary>
                  <span>{desktop.provider.configured ? '服务配置已保存' : '连接云端服务'}</span>
                  <span>{desktop.provider.configured ? '查看 / 修改' : needsRegion ? '选择账号地域' : '需要 API Key'}</span>
                </summary>
                <ProviderSettings compact onDraftStateChange={onDraftStateChange}/>
              </details>
              {desktop.provider.configured && <p className="ob-inline-note">练习时会实际使用麦克风和所选服务。</p>}
            </div>
          </div>}
          {step === 'shortcut' && <ShortcutStage shortcut={desktop.preferences.shortcut} tested={tested} capturing={capturing}/>}
          {lesson && <PracticeStage practice={practice} lesson={lesson} navigating={pending}/>}
          {step === 'ready' && <FinishStage direct={desktop.preferences.deliveryMode === 'direct'} shortcut={desktop.preferences.shortcut} extra={extra}/>}
        </div>
        <p className="ob-stage-caption">{step === 'welcome' ? '切换写法，示例只在本地展示' : step === 'setup' ? '练习时会实际连接所选服务' : '进度保存在本机，可稍后继续'}</p>
      </section>
    </div>
    <footer className="ob-footer"><span>SpeakMode / 开始使用</span><button type="button" className="ob-quiet" aria-pressed={manualReduced} onClick={() => setManualReduced(value => !value)}>{manualReduced ? '已减少动态效果' : '减少动态效果'}</button></footer>
  </div>;
}
