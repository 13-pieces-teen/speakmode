import type {LiveSession} from './contracts';
import {deliveryFeedback} from './deliveryFeedback';

export type RecorderAction = 'copyOutput'|'copyRecovery'|'openResult';
export interface RecorderPresentation {
 state:'idle'|'listening'|'processing'|'settled'|'attention';
 label:string;
 message:string;
 waveform:boolean;
 canStop:boolean;
 close:'cancel'|'dismiss'|null;
 primary:RecorderAction|null;
 showResult:boolean;
 showCaptions:boolean;
}

/** Presentation only. Native session identity, capabilities and receipts remain authoritative. */
export function recorderPresentation(session:LiveSession|null,captionsEnabled=false):RecorderPresentation {
 const phase=(session?.state??'idle').toLowerCase();
 const view:RecorderPresentation={state:'idle',label:'等待开始',message:'',waveform:false,canStop:false,close:null,primary:null,showResult:false,showCaptions:false};
 if(!session)return view;
 // The worker can still report recording while the database releases a
 // cancelled session. Only dismissal is valid during this interval.
 if(session.cancelPending)return {...view,state:'processing',label:'正在取消',close:'dismiss'};
 const starting=phase==='starting',recording=phase==='recording';
 const processing=['finalizingasr','finalizing_asr','rewriting','delivering'].includes(phase);
 if(starting||recording||processing){
  // Native startup also waits for ASR readiness. Microphone feedback starts
  // as soon as real samples arrive, including while the provider connects.
  const listening=(starting||recording)&&session.captureReady===true;
  const stages:Record<string,string>={generation:'正在整理',review:'正在核对内容',repair:'正在修整表达',finalReview:'正在核对成稿',recoveryGeneration:'正在重新整理',recoveryReview:'正在核对重试结果',recoveryRepair:'正在修整重试结果',recoveryFinalReview:'正在核对最终成稿'};
  const copySource=processing&&phase!=='delivering'&&session.canCopyRecovery===true;
  const replay=phase==='finalizingasr'?session.retryAudioProgress:undefined;
  if(replay&&replay.totalMs>0){
   const complete=replay.sentMs>=replay.totalMs;
   return {...view,state:'processing',close:'cancel',showCaptions:captionsEnabled,
    label:!session.providerReady?'正在连接识别服务':complete?'等待识别结果':'正在重试识别',
    message:complete?'录音已发送，正在等待识别结果。':'录音会按原时长发送，完成后可手动复制。',
    primary:copySource?'copyRecovery':null,showResult:copySource};
  }
  const limit=session.recordingLimitRemainingMs===0?'已到录音时长上限，正在完成已录内容。':'';
  return {...view,state:starting||recording?'listening':'processing',label:listening?'正在聆听':starting||recording?'准备录音':phase==='rewriting'?(stages[session.processingStage??'']??'正在整理'):phase==='delivering'?'正在填入':'正在完成识别',
   message:limit+(copySource?'复制后本次不会自动输入，整理将继续。':limit?'完成后请查看结果。':''),
   waveform:listening,canStop:starting||recording,close:phase==='delivering'?null:'cancel',
   primary:copySource?'copyRecovery':null,showResult:copySource,
   showCaptions:(captionsEnabled||!!session.onboardingLesson)&&!session.rewriteFallback&&!starting};
 }
 if(phase==='failed'||phase==='incomplete')return {...view,state:'attention',label:phase==='incomplete'?'识别未完整':'这次口述需要处理',
  message:session.error??session.message??'已有内容仍可恢复。',close:'dismiss',showResult:true,
  primary:session.canCopyRecovery===true?'copyRecovery':'openResult'};
 if(phase==='ready'){
  const delivery=deliveryFeedback(session);
  if(['prepared','dispatched'].includes(session.deliveryState??'')||session.workerReleased!==true)
   return {...view,state:'processing',label:'正在完成',message:session.error??'',showCaptions:false};
  if(session.recordingLimitRemainingMs===0&&!session.error)
   return {...view,state:'settled',label:'本段已完成',message:'已到录音时长上限，结果已保留，请查看后复制。',close:'dismiss',showResult:true,primary:'openResult'};
  if(session.rewriteRecovery&&!delivery?.warning&&!session.error)return {...view,state:'settled',
   label:delivery?.title??'整理结果已保留',message:delivery?.message??'',close:'dismiss',showResult:true,primary:'openResult'};
  if(delivery?.warning||session.error||session.rewriteFallback){
   const canCopy=delivery?.canCopyOutput||!!session.error||!delivery;
   return {...view,state:'attention',label:session.error?'结果需要核对':delivery?.title??'识别原文已保留',
    message:session.error??delivery?.message??'整理未完成，完整识别原文仍可使用。',close:'dismiss',showResult:true,
    primary:canCopy?'copyOutput':'openResult'};
  }
  // A normal unconfirmed dispatch is quiet, never a claim that the host received text.
  return {...view,state:'settled',label:session.deliveryState==='confirmed'?'已填入':session.deliveryState==='unconfirmed'?'口述已结束':'文字已保留',close:'dismiss'};
 }
 if(phase==='cancelled')return {...view,state:'settled',label:'已取消',close:'dismiss'};
 return view;
}
