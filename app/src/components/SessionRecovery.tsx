import {useEffect,useRef,useState,type Ref} from 'react';
import {Button} from '@radix-ui/themes';
import {useDesktop} from '../services/DesktopProvider';
import {errorMessage} from '../services/bridge';
import {recorderPresentation} from '../services/recorderPresentation';
export function SessionRecovery({onOpen,panelRef}:{onOpen:(id:string)=>void;panelRef?:Ref<HTMLElement>}) {
 const desktop=useDesktop(),s=desktop.session;
 const [busy,setBusy]=useState(''),[error,setError]=useState('');
 const [notice,setNotice]=useState<{identity:string;action:string;text:string}|null>(null);
 const [shortBusy,setShortBusy]=useState('');
 const [retryConfiguration,setRetryConfiguration]=useState<'original'|'current'>('original');
 const identity=s?(s.sessionId??s.id)+':'+s.generation:'none';
 const current=useRef(identity),operation=useRef(false),shortOperation=useRef(false);current.current=identity;
 useEffect(()=>{setError('');setNotice(null);setRetryConfiguration('original');},[identity]);
 if(!s)return null;
 const phase=s.state.toLowerCase(),ongoing=['starting','recording','finalizingasr','rewriting'].includes(phase),problem=['failed','incomplete'].includes(phase);
 const view=recorderPresentation(s);
 // A normal dispatch receipt is internal bookkeeping, not a recovery task.
 // Keep genuine delivery/storage problems actionable without claiming receipt
 // by the target app or issuing another paste/navigation side effect.
 const needsAttention=view.state==='attention'||(phase==='ready'&&Boolean(s.error));
 const recovered=desktop.recoveredResult&&!needsAttention?desktop.recoveredResult:null;
 const canReview=problem&&s.workerReleased===true&&!!s.recoveryCandidateId&&!!s.sourceRevisionId;
 const canRetry=!!(s.canRetryAsr||s.canRetryRewrite||(s.canRetrySave&&s.pendingCommitId));
 const retryStyle=canReview?'soft':'solid';
 const copyAction=recovered?'copyOutput':view.primary;
 const copyNotice=notice?.identity===identity&&notice.action===copyAction?notice.text:'';
 const replay=phase==='finalizingasr'?s.retryAudioProgress:undefined;
 const message=recovered?'本次未自动输入，可查看后手动复制。':s.error||view.message;
 if(s.cancelPending)return <section className="session-recovery surface" aria-label="当前口述状态"><h2 className="section-title" role="status">{view.label}</h2></section>;
 if(!ongoing&&!problem&&!needsAttention&&!recovered)return null;
 async function act(name:string){
  const short=['session.cancel','recoverable.copy','result.copy'].includes(name);
  if(!s||shortOperation.current||(!short&&operation.current))return;
  if(short){shortOperation.current=true;setShortBusy(name);}else{operation.current=true;setBusy(name);}setError('');setNotice(null);
  const expectedIdentity=identity;
  try {
   const retry=['rewrite.retry','asr.retry','result.retrySave'].includes(name);
   const result=await desktop.command<{automaticDeliveryRevoked?:boolean}>(name,{sessionId:s.sessionId??s.id,expectedGeneration:s.generation,recoverableContentId:s.recoverableContentId,pendingCommitId:s.pendingCommitId,failedAttemptId:s.asrAttemptId,sourceRevisionId:s.sourceRevisionId,...(retry?{retryConfiguration,...(retryConfiguration==='current'?{expectedProviderVersion:desktop.provider.config.version}:{})}:{})});
   // Clipboard success is authoritative. It does not mutate history or devices.
   if(name==='recoverable.copy'||name==='result.copy'){
    if(current.current===expectedIdentity)setNotice({identity,action:name==='result.copy'?'copyOutput':'copyRecovery',
     text:name==='result.copy'?(recovered==='source'?'识别稿已复制，可切回输入位置粘贴。':'成稿已复制，可切回输入位置粘贴。'):result?.automaticDeliveryRevoked
      ?'已复制已有文字，本次不再自动输入。成稿完成后请手动复制。':'已复制可恢复文本，请核对完整性。'});
   }else await desktop.refresh();
  }catch(e){if(current.current===expectedIdentity)setError(errorMessage(e));}
  finally{if(short){shortOperation.current=false;setShortBusy('');}else{operation.current=false;setBusy('');}}
 }
 const retryDescriptions:Record<string,string>={asr:'可使用保留的完整音频重新识别；成功后先查看结果。',rewrite:'可沿用完整识别稿重新整理；成功后先查看结果。',save:'内容尚未保存成功，可重试本次保存；不会补发到其他应用。'};
 return <section ref={panelRef} tabIndex={-1} className="session-recovery surface" aria-label="当前口述状态">
  <h2 className="section-title">{recovered==='source'?'已采用完整识别稿':recovered?'口述结果已恢复':view.label}</h2>
  {message&&<p role="status" aria-live="polite">{message}</p>}
  {replay&&replay.totalMs>0&&<div className="session-replay">
   <progress aria-label="录音发送进度" value={replay.sentMs} max={replay.totalMs}/>
   <span>已发送 {replay.sentMs>=replay.totalMs?Math.ceil(replay.totalMs/100)/10:Math.floor(replay.sentMs/100)/10} / {Math.ceil(replay.totalMs/100)/10} 秒</span>
  </div>}
  {problem&&(s.canRetryAsr||s.canRetryRewrite||(s.canRetrySave&&s.commitStage==='sourceCheckpoint'))&&<div className="session-recovery-configuration">
   <label>重试配置 <select aria-label="重试使用的服务配置" value={retryConfiguration} disabled={Boolean(busy||shortBusy)} onChange={event=>setRetryConfiguration(event.target.value as 'original'|'current')}>
    <option value="original">录音时的配置</option><option value="current">当前设置</option>
   </select></label>
   <p>{retryConfiguration==='original'?'沿用录音时的服务和模型，使用该服务现有的 Key。':`识别 ${desktop.provider.config.provider} / ${desktop.provider.config.asrModel}，整理 ${desktop.provider.config.rewriteProvider} / ${desktop.provider.config.rewriteModel}。`}
    {s.canRetryAsr?'重新识别保留的音频。':'已保存的识别稿保持原样。'}重试成功后可查看或复制，不会自动输入。</p>
  </div>}
  <div className="session-recovery-actions">
   {canReview&&<Button disabled={Boolean(busy||shortBusy)} onClick={()=>onOpen(s.sessionId??s.id!)}>查看整理候选</Button>}
   {ongoing&&<Button variant="soft" color="gray" disabled={Boolean(shortBusy)} onClick={()=>void act('session.cancel')}>取消本次口述</Button>}
   {view.canStop&&<Button disabled={Boolean(busy||shortBusy)} onClick={()=>void act('session.stop')}>结束口述</Button>}
   {s.canRetryRewrite&&<Button variant={retryStyle} disabled={Boolean(busy||shortBusy)||!s.workerReleased} onClick={()=>void act('rewrite.retry')}>重试整理</Button>}
   {s.canRetryAsr&&<Button variant={retryStyle} disabled={Boolean(busy||shortBusy)||!s.workerReleased} onClick={()=>void act('asr.retry')}>重试识别</Button>}
   {s.canRetrySave&&s.pendingCommitId&&<Button variant={retryStyle} disabled={Boolean(busy||shortBusy)||!s.workerReleased} onClick={()=>void act('result.retrySave')}>重试保存</Button>}
   {copyAction==='copyRecovery'&&<Button variant="soft" disabled={Boolean(shortBusy)} onClick={()=>void act('recoverable.copy')}>复制已有文字</Button>}
   {problem&&<Button variant={canReview||canRetry?'outline':'solid'} disabled={Boolean(busy||shortBusy)||s.workerReleased!==true} onClick={()=>void act('session.start')}>开始下一条口述</Button>}
   {copyAction==='copyOutput'&&<Button disabled={Boolean(shortBusy)} onClick={()=>void act('result.copy')}>{recovered==='source'?'复制识别稿':'复制成稿'}</Button>}
   {phase==='ready'&&(view.showResult||recovered)&&<Button variant="soft" onClick={()=>onOpen(s.sessionId??s.id!)}>{recovered==='source'?'查看识别稿':'查看成稿'}</Button>}
   {recovered&&<Button variant="ghost" color="gray" onClick={desktop.dismissRecoveredResult}>收起提示</Button>}
  </div>
  {problem&&<p>{s.workerReleased===true?'可以继续录音，已有内容会保留在待恢复列表中。':'正在释放本次录音资源，完成后即可继续录音。'}</p>}
  {problem&&<details className="session-recovery-more"><summary>更多恢复方式</summary>
   {s.partial&&<p className="session-recovery-text">{s.partial}</p>}
   {s.workerReleased===false&&<p>正在释放音频资源，完成前请稍候。</p>}
   {s.retryKind&&retryDescriptions[s.retryKind]&&<p>{retryDescriptions[s.retryKind]}</p>}
   <div className="session-recovery-actions">
    {s.canUseSource&&<Button variant="soft" disabled={Boolean(busy||shortBusy)||!s.workerReleased} onClick={()=>void act('result.useSource')}>使用完整识别稿</Button>}
    <Button variant="ghost" color="gray" disabled={Boolean(busy||shortBusy)} onClick={()=>void act('session.cancel')}>放弃本次恢复</Button>
   </div>
   <p className="history-secondary">放弃后清除本次未完成的文字与音频缓存，不影响已经完成的口述记录。</p>
  </details>}
  {((busy&&!recovered&&!replay)||shortBusy)&&<p role="status">正在处理…</p>}{copyNotice&&<p role="status">{copyNotice}</p>}{error&&<p role="alert" className="inline-error">{error}</p>}
 </section>;
}

