import type { OnboardingState } from '../onboarding/types';
import {createContext,useCallback,useContext,useEffect,useRef,useState,type ReactNode} from 'react';
import {desktopAvailable,desktopCommand,errorMessage,subscribeDesktop} from './bridge';
import {initialPreferences,initialProvider,type AppEvent,type AudioDevice,type DailyUsage,type DesktopError,type RecorderModeRequest,type MainResultRequest,type HistoryDetail,type HistoryPage,type HistoryFilter,type LiveSession,type ModeRecord,type NativePreferences,type NativeSnapshot,type ProviderStatus,type DictionarySnapshot,type RetainedRecovery} from './contracts';
import {fromDetail,fromSummary,type Dictation} from '../model';
import {mergeLiveLevel,receiveLevel} from './liveLevel';
import {isPersonalizationConfig} from './personalization';
import {advancePersonalizationReferencePolicy,clearDeletedPersonalizationReferences,emptyPersonalizationReferencePolicy,type PersonalizationReferencePolicy} from './personalizationReferences';
export interface DesktopState {mainResultRequest:MainResultRequest|null;recorderCaptionsEnabled:boolean;onboarding:OnboardingState|null;available:boolean;status:'browser'|'loading'|'ready'|'error';error:string;errors:DesktopError[];recorderModeRequest:RecorderModeRequest|null;preferences:NativePreferences;modes:ModeRecord[];dictionary:DictionarySnapshot|null;usage:DailyUsage;provider:ProviderStatus;devices:AudioDevice[];devicesStatus:'idle'|'loading'|'ready'|'error';session:LiveSession|null;recovery:RetainedRecovery|null;recoveries:RetainedRecovery[];temporaryResult:HistoryDetail|null;capabilities:Record<string,boolean>;personalizationReferences:PersonalizationReferencePolicy}
type RecoveryReceipt={sessionId:string;generation:number;sourceRevisionId:string;kind:'retry'|'source'};
interface DesktopContextValue extends DesktopState {
 recoveredResult:RecoveryReceipt['kind']|null;dismissRecoveredResult:()=>void;
 records:Dictation[];recordsQuery:string;historyFilter:HistoryFilter;recordsFiltered:boolean;historyReadError:string;historyTotal:number;nextCursor:number|null;historyLoading:boolean;query:string;
 command:<T>(name:string,payload?:Record<string,unknown>)=>Promise<T>;refresh:()=>Promise<void>;
 searchHistory:(query:string,filter?:HistoryFilter)=>Promise<void>;loadMore:()=>Promise<void>;loadRecord:(id:string)=>Promise<Dictation>;acceptDetail:(detail:HistoryDetail)=>void;
 acceptDictionary:(snapshot:DictionarySnapshot)=>void;
 acceptPreferences:(preferences:NativePreferences)=>void;
}
const Context=createContext<DesktopContextValue|null>(null);
const emptyUsage:DailyUsage={date:'',count:0,sourceCharCount:0,captureDurationMs:0};
const sessionId=(session:LiveSession|null)=>session?.sessionId??session?.id;
const matchesSession=(identity:{sessionId?:string;generation?:number},session:LiveSession|null)=>!!session&&identity.sessionId===sessionId(session)&&identity.generation===session.generation;
// Keep only identities, never another copy of temporary dictation text. A retry
// can resolve with a *failed* view, and ASR retry advances the generation.
function recoveryReceipt(name:string,payload:Record<string,unknown>,response:unknown):RecoveryReceipt|null {
 const id=payload.sessionId,previous=payload.expectedGeneration;
 if(typeof id!=='string'||typeof previous!=='number'||!response||typeof response!=='object')return null;
 if(name==='result.useSource'){
  const {session,source,output}=response as HistoryDetail;
  if(session?.id!==id||session.generation!==previous||session.status!=='ready'||!source?.id
   ||source.id!==payload.sourceRevisionId||output?.sourceRevisionId!==source.id)return null;
  return {sessionId:id,generation:previous,sourceRevisionId:source.id,kind:'source'};
 }
 const view=response as LiveSession;
 if(view.state!=='ready'||sessionId(view)!==id||!view.sourceRevisionId||view.onboardingLesson
  ||(name!=='asr.retry'&&payload.sourceRevisionId&&view.sourceRevisionId!==payload.sourceRevisionId)
  ||view.generation!==(name==='asr.retry'?previous+1:previous))return null;
 return {sessionId:id,generation:view.generation,sourceRevisionId:view.sourceRevisionId,kind:'retry'};
}
const canOpenMode=(session:LiveSession|null)=>!!session&&!session.cancelPending&&['starting','recording'].includes(session.state.toLowerCase());
const issueKey=(issue:DesktopError)=>[issue.scope,issue.sessionId??'',issue.generation??'',issue.operation??''].join(':');
function withErrors(state:DesktopState,errors:DesktopError[]):DesktopState{return {...state,errors,error:[...new Set(errors.map(issue=>issue.message))].join('；')};}
function putError(state:DesktopState,issue:DesktopError):DesktopState{return withErrors(state,[...state.errors.filter(old=>issueKey(old)!==issueKey(issue)),issue]);}
function clearReadError(state:DesktopState,operation:string):DesktopState{
 const errors=state.errors.filter(issue=>issue.scope!=='transport'||issue.operation!==operation);
 return errors.length===state.errors.length?state:withErrors(state,errors);
}
function withSession(state:DesktopState,session:LiveSession|null):DesktopState {
 // The event receiver has already validated identity, sequence and length.
 // Keep the full ordered list for expanded reading, reusing the old objects.
 if(session?.captionStart!==undefined){
  const {captionStart,captions=[],...rest}=session;
  const previous=state.session?.captions??[];
  session={...rest,captions:captionStart===previous.length&&!captions.length
   ?previous:previous.slice(0,captionStart).concat(captions)};
 }
 session=mergeLiveLevel(state.session,session);
 // Identity changes retire only the old session's errors, never application faults.
 return withErrors({...state,session,recorderModeRequest:matchesSession(state.recorderModeRequest??{},session)&&canOpenMode(session)?state.recorderModeRequest:null},state.errors.filter(issue=>issue.scope!=='session'||matchesSession(issue,session)));
}
function eventIssue(event:AppEvent,current:LiveSession|null):DesktopError|null {
 const payload=event.payload&&typeof event.payload==='object'?event.payload as Record<string,unknown>:{};
 const explicitScope=payload.scope??event.scope;
 const id=typeof payload.sessionId==='string'?payload.sessionId:event.sessionId;
 const generation=typeof payload.generation==='number'?payload.generation:event.generation;
 const scope=explicitScope==='application'||explicitScope==='transport'||explicitScope==='session'?explicitScope:(id!==undefined||generation!==undefined||current?'session':'application');
 // Legacy unscoped errors are attributed at receipt. Native producers must attach
 // identity to session errors so a late error cannot be attributed to a new session.
 const issue:DesktopError={scope,message:errorMessage(event.payload),...(scope==='session'?{sessionId:id??(explicitScope===undefined?sessionId(current):undefined),generation:generation??(explicitScope===undefined?current?.generation:undefined)}:{}),...(scope==='transport'?{operation:'event'}:payload.code==='shortcut_unavailable'?{operation:'shortcut'}:{})};
 return scope==='session'&&!matchesSession(issue,current)?null:issue;
}
export function DesktopProvider({children}:{children:ReactNode}) {
 const available=desktopAvailable();
 const recorderSurface=new URLSearchParams(location.search).get('window')==='recorder';
 const [state,setState]=useState<DesktopState>({mainResultRequest:null,recorderCaptionsEnabled:false,onboarding:null,available,status:available?'loading':'browser',error:'',errors:[],recorderModeRequest:null,preferences:{...initialPreferences},modes:[],dictionary:null,usage:emptyUsage,provider:initialProvider,devices:[],devicesStatus:'idle',session:null,recovery:null,recoveries:[],temporaryResult:null,capabilities:{},personalizationReferences:emptyPersonalizationReferencePolicy});
 // The search field changes before a request finishes. Keep the displayed
 // list's origin so Home never treats filtered results as recent dictations.
 const filterRef=useRef<HistoryFilter>({});
 const [historyReadError,setHistoryReadError]=useState('');
 const [historyFilter,setHistoryFilter]=useState(filterRef.current);
 const [recordsFiltered,setRecordsFiltered]=useState(false);
 const [recordsQuery,setRecordsQuery]=useState('');
 const [records,setRecords]=useState<Dictation[]>([]),[historyTotal,setHistoryTotal]=useState(0),[nextCursor,setNextCursor]=useState<number|null>(null),[historyLoading,setHistoryLoading]=useState(false),[query,setQuery]=useState('');
 const [receipt,setReceipt]=useState<RecoveryReceipt|null>(null),recoveryRun=useRef(0);
 const dismissRecoveredResult=useCallback(()=>{++recoveryRun.current;setReceipt(null);},[]);
 const recoveredResult=receipt&&matchesSession(receipt,state.session)&&state.session?.sourceRevisionId===receipt.sourceRevisionId
  &&state.session.state==='ready'&&state.session.workerReleased===true&&!state.session.cancelPending
  &&!state.session.deliveryState&&!state.session.onboardingLesson?receipt.kind:null;
 const queryRef=useRef(''),listRun=useRef(0),refreshRun=useRef(0),sequence=useRef(-1),alive=useRef(true),refreshTimer=useRef<ReturnType<typeof setTimeout>|undefined>(undefined);
 const details=useRef(new Map<string,Dictation>());
 const listedIds=useRef(new Set<string>());
 const pendingReads=useRef(new Map<string,{version?:string;promise:Promise<Dictation>}>());
 const personalizationPolicy=useRef(emptyPersonalizationReferencePolicy);
 const sessionHead=useRef<{id:string;generation:number;attempt?:string|null;count:number}|null>(null),retiredSessions=useRef(new Map<string,number>());
 // Only an authoritative snapshot can reactivate an older session identity,
 // with a non-older generation. Checkpoint recovery keeps its immutable stored
 // generation; delayed worker events still cannot resurrect a retired identity.
 const acceptSession=useCallback((next:LiveSession|null,authoritative=false)=>{
  const id=sessionId(next),head=sessionHead.current;
  if(next&&id){
   const retired=retiredSessions.current.get(id);
   if((retired!==undefined&&(!authoritative||next.generation<retired))||(head?.id===id&&next.generation<head.generation))return false;
   if(head&&head.id!==id)retiredSessions.current.set(head.id,head.generation);
   if(retired!==undefined)retiredSessions.current.delete(id);
   sessionHead.current={id,generation:next.generation,attempt:next.asrAttemptId,
    count:(next.captionStart??0)+(next.captions?.length??0)};
  }else if(head){retiredSessions.current.set(head.id,head.generation);sessionHead.current=null;}
  if(head&&(head.id!==id||next?.cancelPending||next?.state==='cancelled'))dismissRecoveredResult();
  return true;
 },[dismissRecoveredResult]);
 const command=useCallback(async<T,>(name:string,payload:Record<string,unknown>={}):Promise<T>=>{
  // Only the live recovery controls need a way back to their result. History
  // and practice already display their own output.
  const recovering=(name==='result.useSource'&&!payload.resultId&&!!payload.sourceRevisionId)
   ||(['asr.retry','rewrite.retry','result.retrySave'].includes(name)&&!!payload.retryConfiguration);
  const recovery=recovering?++recoveryRun.current:null;
  const value=await desktopCommand<T>(name,payload);
  if(recovery===recoveryRun.current&&alive.current)setReceipt(recoveryReceipt(name,payload,value));
  if(name==='history.delete'&&typeof payload.sessionId==='string'){
   // Invalidate reads only after a successful delete. A failed refresh must
   // never bring the just-deleted body back into the history or home view.
   const id=payload.sessionId;
   if(sessionHead.current?.id===id)dismissRecoveredResult();
   ++listRun.current;setHistoryLoading(false);
   pendingReads.current.delete(id);details.current.delete(id);
   if(listedIds.current.delete(id)){
    setRecords(previous=>previous.filter(record=>record.id!==id));
    setHistoryTotal(total=>Math.max(0,total-1));
    setNextCursor(cursor=>cursor===null?null:Math.max(0,cursor-1));
   }
  }
  if((name==='personalization.get'||name==='personalization.save')&&isPersonalizationConfig(value)){
   if(value.version<personalizationPolicy.current.version)throw {code:'revisionConflict',message:'画像已更新，请重新读取最新设置；当前草稿仍保留。'};
   const next=advancePersonalizationReferencePolicy(personalizationPolicy.current,value);
   if(next!==personalizationPolicy.current){
    personalizationPolicy.current=next;
    for(const [id,record] of details.current)details.current.set(id,clearDeletedPersonalizationReferences(record,next));
    // Use the current policy inside queued state updates; a newer native reply
    // may arrive before React applies them. Failed saves never reach this path.
    setRecords(previous=>clearDeletedPersonalizationReferences(previous,personalizationPolicy.current));
    setState(previous=>({...clearDeletedPersonalizationReferences(previous,personalizationPolicy.current),personalizationReferences:personalizationPolicy.current}));
   }
  }
  return clearDeletedPersonalizationReferences(value,personalizationPolicy.current);
 },[dismissRecoveredResult]);
 const acceptDictionary=useCallback((dictionary:DictionarySnapshot)=>{setState(prev=>prev.dictionary&&prev.dictionary.version>dictionary.version?prev:{...prev,dictionary});},[]);
 const acceptPreferences=useCallback((preferences:NativePreferences)=>{if(alive.current)setState(prev=>preferences.version<prev.preferences.version?prev:{...prev,preferences});},[]);
 const acceptDetail=useCallback((received:HistoryDetail)=>{
  const detail=clearDeletedPersonalizationReferences(received,personalizationPolicy.current);
  const record=fromDetail(detail,detail.session.storagePolicy==='memoryOnly');
  pendingReads.current.delete(record.id);
  if(!record.temporary)details.current.set(record.id,record);
  if(listedIds.current.has(record.id))setRecords(prev=>prev.map(r=>r.id===record.id?clearDeletedPersonalizationReferences(record,personalizationPolicy.current):r));
  if(record.temporary)setState(prev=>prev.temporaryResult?.session.id===record.id?{...prev,temporaryResult:clearDeletedPersonalizationReferences(detail,personalizationPolicy.current)}:prev);
  return record;
 },[]);
 const loadRecord=useCallback((id:string,version?:string):Promise<Dictation>=>{
  const pending=pendingReads.current.get(id);
  if(pending&&(version===undefined||version===pending.version))return pending.promise;
  const promise:Promise<Dictation>=command<HistoryDetail>('history.get',{sessionId:id}).then(detail=>{
   const current=pendingReads.current.get(id);
   if(current?.promise!==promise){
    // A replacement read or committed edit takes precedence over old IPC.
    const latest=current?.promise??details.current.get(id);
    if(latest)return latest;
    throw new Error('这条口述记录已不可用。');
   }
   return acceptDetail(detail);
  }).finally(()=>{
   if(pendingReads.current.get(id)?.promise===promise)pendingReads.current.delete(id);
  });
  pendingReads.current.set(id,{version,promise});
  return promise;
 },[command,acceptDetail]);
 const fetchHistory=useCallback(async(search:string,cursor:number|null=null,debounce=false)=>{
  if(!available)return;
  const run=++listRun.current,current=()=>alive.current&&run===listRun.current;
  setHistoryLoading(true);
  try {
   if(debounce){
    await new Promise(resolve=>setTimeout(resolve,150));
    if(!current())return;
   }
   const filter=filterRef.current,filtered=Boolean(filter.fromDate||filter.throughDate||filter.modeId);
   const page=await command<HistoryPage>('history.list',{query:search,cursor,limit:20,...(filtered?{filter}:{})});
   if(!current())return;
   const ids=listedIds.current;
   if(cursor===null)ids.clear();
   const mapped:Dictation[]=[],reads:Promise<Dictation>[]=[];
   page.items.forEach((item,index)=>{
    const id=item.sessionId;
    if(ids.has(id))return;
    ids.add(id);
    const cached=details.current.get(id),summary=fromSummary(item);
    // Recompute local date groups across midnight even for unchanged bodies.
    mapped.push(!cached?summary:cached.group===summary.group&&cached.time===summary.time?cached:{...cached,group:summary.group,time:summary.time});
    const changed=cached&&(cached.revision!==summary.revision||cached.sourceRevisionId!==summary.sourceRevisionId||cached.status!==item.status);
    if(changed||(!cached&&cursor===null&&!search&&!filtered&&index<3)){
     reads.push(loadRecord(id,JSON.stringify([summary.revision,summary.sourceRevisionId,item.status])));
    }
   });
   if(cursor===null&&!search&&!filtered){
    // Prune before awaiting details. A newer search may own the cache later.
    for(const id of details.current.keys())if(!ids.has(id))details.current.delete(id);
    for(const [id,pending] of pendingReads.current)if(pending.version!==undefined&&!ids.has(id))pendingReads.current.delete(id);
   }
   setRecordsQuery(search);setRecordsFiltered(filtered);
   setHistoryReadError('');
   setRecords(prev=>clearDeletedPersonalizationReferences(cursor===null?mapped:[...prev,...mapped],personalizationPolicy.current));
   setHistoryTotal(page.total);setNextCursor(page.nextCursor??null);
   setState(prev=>clearReadError(prev,'history'));
   await Promise.allSettled(reads);
  }catch(error){
   if(current()){
    if(cursor===null)setHistoryReadError(errorMessage(error));
    throw error;
   }
  }
  finally {if(current())setHistoryLoading(false);}
 },[available,command,loadRecord]);
 const applySnapshot=useCallback((snap:NativeSnapshot)=>{
  if(!snap||typeof snap!=='object')return;if(typeof snap.sequence==='number'&&snap.sequence<sequence.current)return;
  sequence.current=Math.max(sequence.current,snap.sequence??0);
  const updateSession='session'in snap&&acceptSession(snap.session??null,true);
  setState(prev=>{const current=clearDeletedPersonalizationReferences(snap,personalizationPolicy.current),next={...prev,...('mainResultRequest'in current?{mainResultRequest:current.mainResultRequest??null}:{}),...(typeof current.recorderCaptionsEnabled==='boolean'?{recorderCaptionsEnabled:current.recorderCaptionsEnabled}:{}),...(current.onboarding?{onboarding:current.onboarding}:{}),...(current.preferences&&current.preferences.version>=prev.preferences.version?{preferences:current.preferences}:{}),...(current.modes?{modes:current.modes}:{}),...(current.dictionary&&(!prev.dictionary||current.dictionary.version>=prev.dictionary.version)?{dictionary:current.dictionary}:{}),...(current.usage?{usage:current.usage}:{}),...(current.provider?{provider:current.provider}:{}),...(current.devices?{devices:current.devices}:{}),...('recoveries'in current?{recovery:current.recoveries?.[0]??null,recoveries:current.recoveries??[]}:('recovery'in current?{recovery:current.recovery??null,recoveries:current.recovery?[current.recovery]:[]}:{})),...('temporaryResult'in current?{temporaryResult:current.temporaryResult??null}:{}),...(current.capabilities?{capabilities:current.capabilities}:{}),status:'ready' as const};return updateSession?withSession(next,current.session??null):next;});
 },[acceptSession]);
 const readFailed=useCallback((operation:string,error:unknown)=>{if(alive.current)setState(prev=>putError(prev,{scope:'transport',operation,message:errorMessage(error)}));},[]);
 const refreshDesktop=useCallback(async(initial?:Promise<NativeSnapshot>)=>{
  if(!available)return;
  clearTimeout(refreshTimer.current);
  const run=++refreshRun.current,current=()=>alive.current&&run===refreshRun.current;
  // The subscription already returns a snapshot. Publish each independent read
  // as it completes, without blocking startup on enumeration or detail warmup.
  const snapshot=(initial??command<NativeSnapshot>('state.snapshot')).then(snap=>{
   if(!current())return;
   applySnapshot(snap);
   setState(prev=>clearReadError({...prev,status:'ready'},'snapshot'));
  }).catch(error=>{
   if(current())setState(prev=>putError({...prev,status:'error'},{scope:'transport',operation:'snapshot',message:errorMessage(error)}));
  });
  if(recorderSurface)return snapshot;
  setState(prev=>({...prev,devicesStatus:'loading'}));
  const devices=command<AudioDevice[]>('audio.listDevices').then(devices=>{
   if(current())setState(prev=>clearReadError({...prev,devices,devicesStatus:'ready'},'devices'));
  }).catch(error=>{
   if(current())setState(prev=>putError({...prev,devicesStatus:'error'},{scope:'transport',operation:'devices',message:errorMessage(error)}));
  });
  const history=fetchHistory(queryRef.current).catch(error=>{if(current())readFailed('history',error);});
  const personalization=command('personalization.get').then(()=>{
   if(current())setState(prev=>clearReadError(prev,'personalization'));
  }).catch(error=>{if(current())readFailed('personalization',error);});
  await Promise.all([snapshot,devices,history,personalization]);
 },[available,recorderSurface,command,fetchHistory,applySnapshot,readFailed]);
 const refresh=useCallback(()=>refreshDesktop(),[refreshDesktop]);
 useEffect(()=>{
  alive.current=true;if(!available)return;
  let active=true;let resyncing=false;let queued:AppEvent[]=[];
  const applyIntent=(event:AppEvent)=>{
   if(event.kind==='native.shortcutsReady'){setState(prev=>withErrors(prev,prev.errors.filter(issue=>issue.operation!=='shortcut')));return;}
   if(event.kind==='error'){setState(prev=>{const issue=eventIssue(event,prev.session);return issue?putError(prev,issue):prev;});return;}
   if(event.kind==='recorder.openMode'&&recorderSurface){const payload=event.payload as Partial<RecorderModeRequest>|null;if((event.sessionId!==undefined&&payload?.sessionId!==undefined&&event.sessionId!==payload.sessionId)||(event.generation!==undefined&&payload?.generation!==undefined&&event.generation!==payload.generation))return;const request={sequence:event.sequence,sessionId:event.sessionId??payload?.sessionId??'',generation:event.generation??payload?.generation??-1};setState(prev=>matchesSession(request,prev.session)&&canOpenMode(prev.session)?{...prev,recorderModeRequest:request}:prev);}
  };
  const resync=()=>{if(resyncing)return;resyncing=true;void command<NativeSnapshot>('state.snapshot').then(snap=>{if(!active)return;applySnapshot(snap);setState(prev=>clearReadError(prev,'snapshot'));const pending=queued;queued=[];resyncing=false;pending.sort((a,b)=>a.sequence-b.sequence).forEach(event=>{
   // Snapshots do not contain ephemeral errors/menu intents. Preserve queued
   // intents even when the snapshot's sequence already includes their publication.
   if(event.sequence<=sequence.current&&(event.kind==='error'||event.kind==='recorder.openMode'||event.kind==='native.shortcutsReady'))applyIntent(event);else receive(event);
  });}).catch(e=>{const pending=queued;queued=[];resyncing=false;if(active){readFailed('snapshot',e);pending.filter(event=>event.kind==='error'||event.kind==='native.shortcutsReady').forEach(applyIntent);}});};
  const receive=(event:AppEvent)=>{
   if(!active)return;
   if(event.kind==='level'){
    const raw=event.payload as {level:number;sessionId?:string;generation?:number}|null;
    if(!raw||!Number.isFinite(raw.level))return;
    const payload={...raw,sessionId:raw.sessionId??event.sessionId,generation:raw.generation??event.generation};
    const receivedAt=performance.now();
    setState(prev=>{
     // Only the recorder and onboarding practice display a live meter.
     if(!recorderSurface&&!prev.session?.onboardingLesson)return prev;
     const session=receiveLevel(prev.session,payload,receivedAt);
     return session===prev.session?prev:{...prev,session};
    });
    return;
   }
   if(resyncing){queued.push(event);return;}
   if(typeof event.sequence==='number'&&event.sequence<=sequence.current)return;
   if(sequence.current>=0&&event.sequence>sequence.current+1){queued.push(event);resync();return;}
   if(event.kind==='snapshot'){applySnapshot({...event.payload as NativeSnapshot,sequence:event.sequence});return;}
   if(event.kind==='session'){
    const next=event.payload as LiveSession|null,head=sessionHead.current;
    if(next?.captionStart!==undefined){
     const offset=next.captionStart;
     // A channel can fire before the initial subscription resolves. Never
     // append to a different attempt or silently display a truncated prefix.
     if(!head||head.id!==sessionId(next)||head.generation!==next.generation
      ||!head.attempt||head.attempt!==next.asrAttemptId||!Array.isArray(next.captions)
      ||!Number.isSafeInteger(offset)||offset<1||offset>head.count){
      resync();return;
     }
    }
    sequence.current=event.sequence;
    if((next===null||typeof next==='object')&&acceptSession(next))
     setState(prev=>withSession(prev,clearDeletedPersonalizationReferences(next,personalizationPolicy.current)));
    return;
   }
   sequence.current=event.sequence;
   if(event.kind==='error'||event.kind==='recorder.openMode'||event.kind==='native.shortcutsReady'){applyIntent(event);return;}
   clearTimeout(refreshTimer.current);refreshTimer.current=setTimeout(()=>{if(recorderSurface)resync();else void refresh();},80);
  };
  const initial=subscribeDesktop(receive).then(snap=>{
   if(active)setState(prev=>clearReadError(prev,'subscribe'));
   return active&&snap.sequence<sequence.current?command<NativeSnapshot>('state.snapshot'):snap;
  },error=>{
   if(!active)throw error;
   readFailed('subscribe',error);
   return command<NativeSnapshot>('state.snapshot');
  });
  void refreshDesktop(initial);
  const visible=()=>{if(document.visibilityState==='visible')void refresh();};document.addEventListener('visibilitychange',visible);
  return()=>{active=false;alive.current=false;++refreshRun.current;++listRun.current;pendingReads.current.clear();clearTimeout(refreshTimer.current);document.removeEventListener('visibilitychange',visible);};
 },[available,recorderSurface,command,applySnapshot,refresh,refreshDesktop,acceptSession,readFailed]);
 const searchHistory=useCallback(async(search:string,filter:HistoryFilter={})=>{
  const previous=filterRef.current;
  // Home can open a specific calendar date before the History view mounts.
  // Never expose records from the old range while waiting for that page.
  if(previous.fromDate!==filter.fromDate||previous.throughDate!==filter.throughDate||previous.modeId!==filter.modeId){
   listedIds.current.clear();
   setRecords([]);setHistoryTotal(0);
  }
  setHistoryReadError('');
  filterRef.current=filter;setHistoryFilter(filter);
  queryRef.current=search;setQuery(search);setNextCursor(null);
  await fetchHistory(search,null,Boolean(search));
 },[fetchHistory]);
 const loadMore=useCallback(async()=>{
  if(!historyLoading&&nextCursor!==null)await fetchHistory(queryRef.current,nextCursor);
 },[fetchHistory,historyLoading,nextCursor]);
 return <Context.Provider value={{...state,recoveredResult,dismissRecoveredResult,records,recordsQuery,recordsFiltered,historyFilter,historyReadError,historyTotal,nextCursor,historyLoading,query,command,refresh,searchHistory,loadMore,loadRecord,acceptDetail,acceptDictionary,acceptPreferences}}>{children}</Context.Provider>;
}
export function useDesktop(){const value=useContext(Context);if(!value)throw new Error('DesktopProvider is required');return value;}



