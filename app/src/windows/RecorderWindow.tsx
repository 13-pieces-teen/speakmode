import {useCallback,useEffect,useRef,useState} from 'react';
import {CheckCircledIcon,CircleBackslashIcon,ClockIcon,Cross2Icon,ExclamationTriangleIcon,InfoCircledIcon} from '@radix-ui/react-icons';
import {useDesktop} from '../services/DesktopProvider';
import {errorMessage} from '../services/bridge';
import type {LiveSession} from '../services/contracts';
import {recorderPresentation,type RecorderAction,type RecorderPresentation} from '../services/recorderPresentation';
import {useRecorderSize} from './useRecorderSize';
import {CaptionStrip} from './CaptionStrip';
import {RecorderWaveform} from './RecorderWaveform';
import {RecorderModeMenu} from './RecorderModeMenu';
import './recorder.css';

function statusIcon(view:RecorderPresentation,session:LiveSession|null,attention:boolean){
 if(view.waveform)return <span className="recorder-live-dot"/>;
 if(attention)return <ExclamationTriangleIcon/>;
 if(view.state==='processing'||view.canStop)return <span className="recorder-progress"/>;
 if(session?.state.toLowerCase()==='cancelled')return <CircleBackslashIcon/>;
 if(view.state==='idle')return <ClockIcon/>;
 if(session?.deliveryState==='unconfirmed')return <InfoCircledIcon/>;
 return <CheckCircledIcon className="recorder-success"/>;
}

export function RecorderWindow(){
 const desktop=useDesktop(),session=desktop.session;
 const identity=session?(session.sessionId??session.id)+':'+session.generation:'none';
 const identityRef=useRef(identity);identityRef.current=identity;
 const operation=useRef(0),pendingOwner=useRef<string|null>(null);
 const [menu,setMenu]=useState(false),[localError,setLocalError]=useState<{identity:string;message:string}|null>(null);
 const [busyIdentity,setBusyIdentity]=useState<string|null>(null),[copyReceipt,setCopyReceipt]=useState<{owner:string;action:RecorderAction;source?:string|null}|null>(null);
 const assembly=useRef<HTMLElement>(null),[menuElement,setMenuElement]=useState<HTMLDivElement|null>(null);
 const view=recorderPresentation(session,desktop.recorderCaptionsEnabled);
 const busy=busyIdentity===identity,menuOpen=menu&&view.canStop;
 // Copying early text must never mark a later full source or final draft as copied.
 const copied=copyReceipt?.owner===identity&&copyReceipt.action===view.primary&&copyReceipt.source===session?.sourceRevisionId;
 const {error:resizeError,menuReady}=useRecorderSize(assembly,menuElement,menuOpen,desktop.available,desktop.command,identity);
 const localMessage=localError?.identity===identity?localError.message:'';
 const presentationError=localMessage||desktop.error||resizeError||session?.error||'';
 const attention=view.state==='attention'||!!presentationError;
 const details=attention||view.showResult||view.showCaptions||session?.recordingLimitRemainingMs!=null;
 useEffect(()=>{setLocalError(null);setBusyIdentity(null);setCopyReceipt(null);},[identity]);
 async function act(name:string,payload:Record<string,unknown>={}){
  if(pendingOwner.current===identity)return false;
  const owner=identity,token=++operation.current;pendingOwner.current=owner;setBusyIdentity(owner);setLocalError(null);
  const owns=()=>identityRef.current===owner&&operation.current===token;
  try{await desktop.command(name,{sessionId:session?.sessionId??session?.id,expectedGeneration:session?.generation,...payload});if(owns()&&(name==='session.stop'||name==='session.cancel'||name==='session.selectMode'))setMenu(false);return true;}
  catch(e){if(owns())setLocalError({identity:owner,message:errorMessage(e)});return false;}
  finally{if(operation.current===token)pendingOwner.current=null;if(owns())setBusyIdentity(null);}
 }
 async function perform(action:RecorderAction){
  if(action==='openResult'){await act('app.showMain',{currentResult:true});return;}
  const owner=identity,recovery=action==='copyRecovery';
  setCopyReceipt(null);
  if(await act(recovery?'recoverable.copy':'result.copy',recovery?{recoverableContentId:session?.recoverableContentId}:{})&&identityRef.current===owner){
   setCopyReceipt({owner,action,source:session?.sourceRevisionId});
  }
 }
 const reportCaptionRender=useCallback((token:string,asrAttemptId:string|null)=>{
  void desktop.command('session.captionRendered',{sessionId:session?.sessionId??session?.id,expectedGeneration:session?.generation,asrAttemptId,token}).catch(()=>{});
 },[desktop.command,session?.sessionId,session?.id,session?.generation]);
 const openLabel=session?.state.toLowerCase()==='ready'?'查看结果':'查看恢复';
 const actionLabel=view.primary==='copyRecovery'?'复制已有文字':view.primary==='copyOutput'?'复制文字':openLabel;
 const canOpen=(view.showResult||(presentationError&&session?.state.toLowerCase()==='ready'))&&view.state!=='processing'&&view.primary!=='openResult';
 return <main className="recorder-surface"><section ref={assembly} className="recorder-assembly" data-mode-open={menuOpen} data-details={details} aria-label="录音浮层">
  {!desktop.available&&<p className="recorder-environment" role="status">请在桌面应用中打开，浏览器不会录音或生成字幕。</p>}
  <div className="recorder-toolbar" data-state={attention?'attention':view.state} role="group" aria-label="口述控制">
   <RecorderModeMenu identity={identity} canSelect={view.canStop} busy={busy} open={menuOpen} onOpenChange={setMenu} element={menuElement} setElement={setMenuElement} ready={menuReady} onSelect={(modeId,revision)=>{setMenu(false);void act('session.selectMode',{modeId,revision});}}/>
   <button className="recorder-action" aria-label={view.close==='dismiss'?'收起提示':'取消本次口述'} title={view.close==='dismiss'?'收起提示，保留已有内容':'取消本次口述'} disabled={!desktop.available||!view.close||busy} onClick={()=>void act(view.close==='dismiss'?'window.dismissRecorder':'session.cancel')}><Cross2Icon aria-hidden="true"/></button>
   <div className="recorder-level" role="status" aria-live="polite" aria-atomic="true">
    <span className="recorder-signal" aria-hidden="true">{statusIcon(view,session,attention)}</span>
    <span className="recorder-phase" title={view.label}>{view.label}</span>
    {view.waveform&&<RecorderWaveform key={identity} level={session?.level??0} receivedAt={session?.levelReceivedAt}/>}
   </div>
   <div className="recorder-action-slot">{view.canStop&&<button className="recorder-action recorder-finish" aria-label="结束本次口述" title="结束并整理" disabled={!desktop.available||busy} onClick={()=>void act('session.stop')}><span aria-hidden="true"/></button>}</div>
  </div>
  {view.showCaptions&&<CaptionStrip key={identity} identity={identity} session={session} reportRender={reportCaptionRender}/>}
  {view.canStop&&session?.recordingLimitRemainingMs!=null&&<p className="recorder-limit-warning" role="status"><ClockIcon aria-hidden="true"/><span>本次录音还可继续 <strong>{Math.ceil(session.recordingLimitRemainingMs/1000)} 秒</strong>，请结束后另起一段。</span></p>}
  {(attention||view.showResult)&&<div className="recorder-recovery" role={presentationError?'alert':'status'} aria-live="polite">
   {(presentationError||view.message)&&<p>{presentationError||view.message}</p>}
   {copied&&<p className="recorder-copy-notice">{view.primary==='copyRecovery'?'已复制当时收到的文字，请核对完整性。':'已复制，可回到输入框粘贴。'}</p>}
   {(canOpen||view.primary)&&<div className="recorder-recovery-actions">
    {canOpen&&<button type="button" disabled={!desktop.available||busy} onClick={()=>void perform('openResult')}>{openLabel}</button>}
    {view.primary&&<button type="button" className="recorder-primary" disabled={!desktop.available||busy} onClick={()=>void perform(view.primary!)}>{copied&&view.primary==='copyOutput'?'已复制':actionLabel}</button>}
   </div>}
  </div>}
 </section></main>;
}

