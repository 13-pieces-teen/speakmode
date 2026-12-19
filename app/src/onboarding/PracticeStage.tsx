import {MicrophoneIcon} from '../components/VoiceMark';
import {CopyAction} from '../components/CopyAction';
import {ModeIcon} from '../components/ui';
import {fromDetail} from '../model';
import {useDesktop} from '../services/DesktopProvider';
import {Keycap} from './GuideStages';
import type {OnboardingLesson} from './types';
import type {usePractice} from './usePractice';

type Practice = ReturnType<typeof usePractice>;

export function practiceResult(practice: Practice) {
  const output = practice.ready ? practice.detail?.output : null;
  const recovered = !!output?.rewriteRecovery;
  const recoveryMessage = output?.rewriteRecovery?.kind === 'automaticRewrite'
    ? '原指令未完成，已用自动整理保留成稿。可以核对结果或重试原指令。'
    : output?.rewriteRecovery?.kind === 'basicCleanup' ? '已完成基础整理。可以核对结果或重试原指令。'
    : '已保留通过原意检查的整理稿。可以核对结果或重试原指令。';
  const original = !recovered && (!!output?.rewriteFallback || output?.kind === 'useSource');
  const reason = output?.rewriteFallback === 'timeout' ? '整理超时'
    : output?.rewriteFallback === 'serviceUnavailable' ? '整理服务暂时不可用'
    : output?.rewriteFallback === 'meaningRisk' ? '整理结果未通过原意检查' : '整理未完成';
  return {output, original, recovered, recoveryMessage, reason, fallback: original || recovered};
}

function Level({value}:{value:number}) {
  const level = Math.max(0,Math.min(1,value));
  return <div className="ob-level" role="meter" aria-label="麦克风输入音量" aria-valuemin={0} aria-valuemax={1} aria-valuenow={level}>
    {Array.from({length:11},(_,i) => <i key={i} style={{transform:'scaleY(' + Math.max(.08,Math.min(1,level * 3) * (1 - Math.abs(5 - i) / 8)) + ')'}} />)}
  </div>;
}

export function PracticeStage({practice, lesson, navigating}:{practice:Practice;lesson:OnboardingLesson;navigating:boolean}) {
  const desktop = useDesktop();
  const {session, detail, busy, recording, pending, rewriting, loading} = practice;
  const {output, original, recovered, recoveryMessage, reason, fallback} = practiceResult(practice);
  const finalOnly = desktop.provider.config.provider === 'google';
  const phase = session?.state.toLowerCase();
  const status = practice.cancelling ? '正在取消' : recording
    ? !session?.captureReady ? '正在启动麦克风' : !finalOnly && !session.providerReady ? '正在连接识别服务' : '正在录音'
    : rewriting ? '正在重新整理' : busy ? phase === 'finalizingasr' ? '正在识别' : '正在处理'
    : loading ? '正在读取结果' : output ? original ? '原文已保留' : '成稿已就绪'
    : phase === 'cancelled' ? '录音已取消' : session?.error || practice.error ? '请检查提示' : '准备录音';
  const prompt = recording ? finalOnly ? '说完后结束录音，Google 会在录音结束后转写。' : '说完后再按一次快捷键，或点击「结束录音」。'
    : busy || loading ? '正在处理这次口述，请稍候。'
    : practice.canReload ? '暂时无法读取这次口述的结果，请重新读取。'
    : session?.error ? '可以按下方提示重试，或重新录音。'
    : '按快捷键或点击「开始录音」，试着说一句话。';
  const idle = !session || phase === 'cancelled';
  const blocked = navigating || pending || loading;
  return <div className="ob-practice-card">
    <div className="ob-card-heading">
      <ModeIcon mode={lesson === 'chat' ? '自动' : '列成清单'}/>{lesson === 'chat' ? '智能整理' : '列成清单'}
      <span className="ob-badge">练习 · 仅预览</span>
    </div>
    <div className={'ob-result' + (output ? ' ob-result-ready' : '')}>
      {!idle && <div className="ob-result-label">
        <span>{output ? original ? '识别原文' : '整理结果' : recording ? '正在听你说' : busy || loading ? status : '你的口述'}</span>
        {!output && <Keycap value={desktop.preferences.shortcut}/>}
      </div>}
      {idle ? <div className="ob-record-prompt">
        <span><MicrophoneIcon/></span>
        <p>按 <Keycap value={desktop.preferences.shortcut}/> 或点击「开始录音」</p>
        <small>{finalOnly ? '结束录音后显示识别文字' : '录音时，识别文字会显示在这里'}</small>
      </div> : output
        ? <div className="ob-result-text" tabIndex={0} aria-label={original ? '识别原文' : '练习成稿'}>{output.blocks.map(block => block.text).join('\n\n')}</div>
        : <div className="ob-live-text" aria-label="口述内容">{session?.partial || prompt}</div>}
    </div>
    {output && <p className={'ob-result-note' + (fallback ? ' ob-warning' : '')} role="status">
      {rewriting ? '正在用同一份识别原文重新整理，无需重录。'
        : recovered ? recoveryMessage
        : original ? reason + '，已保留识别原文。可以重试整理或确认原文。'
        : lesson === 'chat' ? '对照原文，看看改口后的信息是否准确。' : '检查每项任务的顺序、条件和时间。'}
    </p>}
    <div className="ob-record-controls">
      <div className="ob-record-status"><Level value={recording ? session?.level ?? 0 : 0}/><span role="status">{status}</span></div>
      <button type="button" className={'ob-record-button' + (recording ? ' ob-recording' : '')}
        disabled={blocked || (!recording && busy) || !desktop.available} onClick={() => void practice.perform(recording ? 'session.stop' : 'session.start')}>
        {recording ? <><span className="ob-stop"/>结束录音</> : <><MicrophoneIcon/>{idle ? '开始录音' : '再说一次'}</>}
      </button>
      {practice.canCancel && <button type="button" className="ob-link" disabled={practice.cancelling} onClick={() => void practice.perform('session.cancel')}>取消本次练习</button>}
      {practice.canCancelRewrite && <button type="button" className="ob-link" onClick={() => void practice.cancelRewrite()}>取消整理</button>}
    </div>
    {session?.error && <p className="ob-error" role="alert">{session.error}</p>}
    {!busy && <div className="ob-recovery-actions">
      {output && fallback && <button type="button" className="ob-retry-rewrite" disabled={blocked} onClick={() => void practice.retryRewrite()}>{rewriting ? '正在重试整理…' : '重试整理，无需重录'}</button>}
      {practice.canRetryAsr && <button type="button" className="ob-link" disabled={blocked} onClick={() => void practice.perform('asr.retry')}>重试识别</button>}
      {practice.canRetryRewrite && <button type="button" className="ob-link" disabled={blocked} onClick={() => void practice.perform('rewrite.retry')}>重试整理</button>}
      {practice.canRetrySave && <button type="button" className="ob-link" disabled={blocked} onClick={() => void practice.perform('result.retrySave')}>重试保存</button>}
      {practice.canUseSource && <button type="button" className="ob-link" disabled={blocked} onClick={() => void practice.perform('result.useSource')}>使用识别原文</button>}
      {practice.canReload && <button type="button" className="ob-link" disabled={blocked} onClick={practice.reload}>重新读取结果</button>}
      {output && detail && !rewriting && <CopyAction record={fromDetail(detail,detail.session.storagePolicy === 'memoryOnly')} label={original ? '复制识别原文' : '复制成稿'}/>}
    </div>}
  </div>;
}
