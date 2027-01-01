import { hasPrimaryModifier, primaryAria, primaryModifier } from '../platform';
import {Fragment,useCallback,useEffect,useId,useMemo,useRef,useState} from 'react';
import {Button,DropdownMenu,Select,TextArea} from '@radix-ui/themes';
import {ArrowLeftIcon,ChevronDownIcon,ChevronUpIcon,ClockIcon,InfoCircledIcon,Pencil2Icon,ReaderIcon,ResetIcon,TimerIcon,TrashIcon} from '@radix-ui/react-icons';
import {characterDiff,type Candidate,type Dictation,type Mode} from '../model';
import {ModeBadge,ModeIcon,ModeSelector,RecordText} from './ui';
import {CopyAction} from './CopyAction';
import {HistoryReader,findMatches} from './HistoryReader';
import {focusInView} from './focusInView';
import {useModes} from '../hooks/useModes';
import {quickCommands,isPersonalMode} from '../modes';
import {useDictations} from '../hooks/useDictations';
import {useDesktop} from '../services/DesktopProvider';
import {errorMessage} from '../services/bridge';
import {useNavigationGuard} from './NavigationGuard';
import {buildRestorePreview,captureRestoreSelection,type RestoreSelection} from './restoreSelection';
import {TermCorrectionPanel} from './TermCorrectionPanel';
import {CandidateComparison} from './CandidateComparison';
import {PersonalizationReference} from './PersonalizationReference';
import {ConfirmedContextEditor,ConfirmationSummary} from './ConfirmedContextEditor';
import type {ConfirmedContext,HistoryDetail as HistoryReceipt,WritingReceipt} from '../services/contracts';
import './HistoryDetail.css';
function WritingReference({receipt}:{receipt:WritingReceipt}) {
 const scene={general:'按内容判断',chat:'聊天消息',document:'文档写作',email:'邮件沟通',technical:'技术沟通'}[receipt.scene];
 return <p className="history-writing-reference">成稿参考：{[scene,receipt.language==='english'?'英文成稿':'跟随口述语言',receipt.contextUsed?'已参考输入位置':''].filter(Boolean).join(' · ')}</p>;
}
export interface HistoryRewriteRequest {id:string;mode:Mode;token:string}
interface Props {
 record:Dictation;onBack:()=>void;keyword?:string;
 rewriteRequest?:HistoryRewriteRequest|null;onRewriteHandled?:(token:string)=>void;
}
export function HistoryDetail({record,onBack,keyword='',rewriteRequest,onRewriteHandled}:Props) {
 const actions=useDictations(),desktop=useDesktop(),{findMode,modes}=useModes(),navigation=useNavigationGuard();
 const [extra,setExtra]=useState<'compare'|'versions'|'reference'|null>(null);
 const compareOpen=extra==='compare';
 const [modeOpen,setModeOpen]=useState(false),[draftMode,setDraftMode]=useState<Mode>(record.mode),[candidate,setCandidate]=useState<Candidate|null>(null);
 const [notice,setNotice]=useState(''),[error,setError]=useState(''),[busy,setBusy]=useState(''),[editing,setEditing]=useState(false),[editText,setEditText]=useState(''),[deleteOpen,setDeleteOpen]=useState(false);
 const [correcting,setCorrecting]=useState(false);
 const [confirmedContext,setConfirmedContext]=useState<ConfirmedContext|undefined>(record.detail?.output?.confirmedContext);
 useEffect(()=>{setConfirmedContext(record.detail?.output?.confirmedContext);},[record.id,record.revision]);
 const [candidateBaseline,setCandidateBaseline]=useState(''),[candidateText,setCandidateText]=useState('');
 const [restoreBlock,setRestoreBlock]=useState(''),[restoreSource,setRestoreSource]=useState(''),[sourceSelection,setSourceSelection]=useState<RestoreSelection|null>(null),[targetSelection,setTargetSelection]=useState<RestoreSelection|null>(null);
 const editBaseline=useRef(record);
 const candidateRunId=useRef<string|null>(null);
 const run=useRef(0),recordRef=useRef(record),actionsRef=useRef(actions),busyRef=useRef(false),heading=useRef<HTMLHeadingElement>(null),editor=useRef<HTMLTextAreaElement>(null);
 const modeTrigger=useRef<HTMLButtonElement>(null),recoveryTrigger=useRef<HTMLButtonElement>(null),candidateTrigger=useRef<HTMLButtonElement|null>(null),correctionTrigger=useRef<HTMLButtonElement>(null),deleteTrigger=useRef<HTMLButtonElement>(null);
 const modeHeading=useRef<HTMLHeadingElement>(null),deleteHeading=useRef<HTMLHeadingElement>(null),candidateHeading=useRef<HTMLHeadingElement>(null);
 const rewriteStatus=useRef<HTMLSpanElement>(null),secondaryActions=useRef<HTMLDivElement>(null);
 recordRef.current=record;actionsRef.current=actions;
 const versionsId=useId(),referenceId=useId();
 const panelId=useId(),candidateId=useId(),compareId=useId(),correctionId=useId(),deleteId=useId(),quickHintId=useId();
 const handledRewrite=useRef<string|null>(null);
 const output=record.detail?.output,source=record.detail?.source;
 const reference=output?.writingReceipt?.personalization;
 const referenceCleared=Boolean(output?.writingReceipt?.referenceCleared||reference?.referenceCleared);
 const missingMode=isPersonalMode(draftMode)&&!findMode(draftMode);
 const requiresConfirmation=record.modified||Boolean(output?.confirmedContext);
 const rewriteDisabled=Boolean(busy)||Boolean(candidate)||editing||correcting||!source?.complete;
 const currentText=useMemo(()=>record.current.join('\n\n'),[record.current]);
 const originalText=useMemo(()=>record.source.join('\n\n'),[record.source]);
 const canSwitch=Boolean(output && source);
 const matchesCurrent=useMemo(()=>keyword && findMatches(currentText,keyword,1).length>0,[currentText,keyword]);
 const matchesOriginal=useMemo(()=>keyword && findMatches(originalText,keyword,1).length>0,[originalText,keyword]);
 const [sourceView,setSourceView]=useState(Boolean(canSwitch && !matchesCurrent && matchesOriginal));
 const showingOriginal=!output || (canSwitch && sourceView && !editing && !correcting);
 const visibleText=showingOriginal?originalText:currentText;
 const charCount=useMemo(()=>Array.from(visibleText.replace(/\s/g,'')).length,[visibleText]);
 const recovery=desktop.session;
 const reviewableRecovery=!output&&source?.complete&&recovery?.workerReleased===true&&['failed','incomplete'].includes(recovery.state.toLowerCase())
  &&(recovery.sessionId??recovery.id)===record.id&&recovery.generation===record.detail?.session.generation&&recovery.sourceRevisionId===source.id&&recovery.recoveryCandidateId
  ?{generation:recovery.generation,candidateId:recovery.recoveryCandidateId}:null;
 const recoveryOwner=reviewableRecovery?`${record.id}:${reviewableRecovery.generation}:${source?.id}:${reviewableRecovery.candidateId}`:null;
 const recoveryOwnerRef=useRef(recoveryOwner);recoveryOwnerRef.current=recoveryOwner;
 useEffect(()=>{setRestoreBlock('');setRestoreSource('');setSourceSelection(null);setTargetSelection(null);},[record.id,record.revision,source?.id]);
 const dirty=(editing&&editText!==editBaseline.current.current.join('\n\n'))||candidate!==null;
 const mounted=useRef(true);
 useEffect(()=>{mounted.current=true;focusInView(heading.current);return()=>{mounted.current=false;run.current++;const runId=candidateRunId.current;candidateRunId.current=null;if(runId)void actionsRef.current.cancelCandidate(record.id,runId).catch(()=>{});navigation.register(null);};},[record.id,navigation.register]);
 useEffect(()=>{
  const title=modeHeading.current;
  if(!modeOpen||!title)return;
  title.focus({preventScroll:true});
  // Show the choices and their action together, without jumping past the trigger.
  const panel=title.closest('section');
  if(panel)panel.scrollIntoView({block:'nearest',inline:'nearest'});
 },[modeOpen]);
 useEffect(()=>{
  // The submit button becomes disabled. Keep keyboard focus inside the panel for Escape and Tab.
  if(modeOpen&&busy==='candidate')rewriteStatus.current?.focus({preventScroll:true});
 },[modeOpen,busy]);
 useEffect(()=>{
  if(extra)secondaryActions.current?.scrollIntoView({block:'nearest',inline:'nearest'});
 },[extra]);
 useEffect(()=>{if(deleteOpen)focusInView(deleteHeading.current);},[deleteOpen]);
 useEffect(()=>{if(candidate)focusInView(candidateHeading.current);},[candidate]);
 const saveEdit=useCallback(async()=>{if(!editText.trim())throw new Error('结果不能为空。');const current=editBaseline.current;await actionsRef.current.edit(current,[{id:crypto.randomUUID(),text:editText,sourceRefs:[]}]);if(mounted.current){setEditing(false);setNotice('已保存手动修改，可撤销；其他应用中的内容未改变。');}},[editText]);
 const saveCandidate=useCallback(async()=>{
  if(!candidate)throw new Error('请先生成候选。');
  if(!candidateText.trim())throw new Error('结果不能为空。');
  const current=recordRef.current;
  if(candidate.baseRevision!==current.revision)throw new Error('当前版本已变化，请重新生成后保存。');
  await actionsRef.current.adopt(current,candidate,candidateText);
  if(candidateRunId.current===candidate.native.id){candidateRunId.current=null;if(mounted.current)setCandidate(null);}
 },[candidate,candidateText]);
 useEffect(()=>{if(correcting)return;navigation.register({dirty,pending:Boolean(busy),save:candidate?async()=>{await perform('adopt',saveCandidate,'已保存你的选择，可撤销。');}:saveEdit,discard:()=>{setEditing(false);if(candidate)void cancelCandidate();}});return()=>navigation.register(null);},[dirty,saveEdit,saveCandidate,correcting,navigation.register,busy,candidate]);
 async function perform(label:string,action:()=>Promise<unknown>,message:string){if(busyRef.current)return;busyRef.current=true;setBusy(label);setError('');try{await action();if(mounted.current)setNotice(message);}catch(e){if(mounted.current)setError(errorMessage(e));throw e;}finally{busyRef.current=false;if(mounted.current)setBusy('');}}
 function guarded(action:()=>void){navigation.request(action);}
 function closeCorrection(){setCorrecting(false);requestAnimationFrame(()=>focusInView(correctionTrigger.current));}
 function closeDelete(){setDeleteOpen(false);requestAnimationFrame(()=>focusInView(deleteTrigger.current));}
 function openMode(mode:Mode=isPersonalMode(record.mode)&&!findMode(record.mode)?'自动':record.mode){
  setDraftMode(mode);
  setConfirmedContext(output?.confirmedContext);
  setNotice('');setError('');setDeleteOpen(false);setModeOpen(true);
 }
 // Home only preselects an instruction. Even on retry or StrictMode replay
 // the paid rewrite must originate from a button in the detail view.
 useEffect(()=>{
  if(!rewriteRequest||rewriteRequest.id!==record.id||handledRewrite.current===rewriteRequest.token)return;
  handledRewrite.current=rewriteRequest.token;
  onRewriteHandled?.(rewriteRequest.token);
  if(editing||correcting||candidate||busy)return;
  if(!source?.complete){setError('识别稿尚不完整，暂时无法改写。');return;}
  openMode(rewriteRequest.mode);
 },[rewriteRequest,onRewriteHandled,record.id,source?.complete,editing,correcting,candidate,busy]);
 function quickRewrite(mode:Mode){
  if(rewriteDisabled||!desktop.available||modeOpen)return;
  openMode(mode);
  // An adopted/edited draft may include material absent from the speech.
  if(!requiresConfirmation)void generate(mode,undefined);
 }
 async function closeMode(){setModeOpen(false);setError('');setConfirmedContext(output?.confirmedContext);const cancellation=busy==='candidate'?cancelCandidate():undefined;const generation=run.current;requestAnimationFrame(()=>{if(mounted.current&&run.current===generation)focusInView(modeTrigger.current);});await cancellation;}
 async function generate(mode:Mode,context?:ConfirmedContext){
  if(busy||!source?.complete||!desktop.available)return;
  const generation=++run.current,runId=crypto.randomUUID();
  candidateTrigger.current=modeTrigger.current;candidateRunId.current=runId;
  setCandidate(null);setCandidateText('');setCandidateBaseline(record.current.join('\n\n'));
  setBusy('candidate');setError('');setNotice('');
  try{
   const next=await actions.generate(record,mode,runId,context);
   if(!mounted.current||run.current!==generation||candidateRunId.current!==runId)return;
   if(next.native.id!==runId||next.native.sessionId!==record.id||next.native.sourceRevisionId!==record.sourceRevisionId||next.baseRevision!==record.revision)
    throw new Error('这条候选的来源或版本已变化，请重新打开核对。');
   setCandidateText(next.texts.join('\n\n'));setCandidate(next);setModeOpen(false);
  }catch(e){
   if(mounted.current&&run.current===generation)setError(errorMessage(e));
   if(candidateRunId.current===runId){candidateRunId.current=null;void actionsRef.current.cancelCandidate(record.id,runId).catch(()=>{});}
  }finally{if(mounted.current&&run.current===generation)setBusy('');}
 }
 async function reviewRecovery(){
  if(!reviewableRecovery||busyRef.current||candidateRunId.current)return;
  busyRef.current=true;const generation=++run.current,runId=crypto.randomUUID(),owner=recoveryOwner;
  candidateTrigger.current=recoveryTrigger.current;candidateRunId.current=runId;setCandidateText('');setCandidateBaseline(record.source.join('\n\n'));setBusy('recoveryCandidate');setError('');setNotice('');
  const owns=()=>mounted.current&&run.current===generation&&candidateRunId.current===runId&&recoveryOwnerRef.current===owner;
  try{
   const next=await actions.reviewRecovery(record,reviewableRecovery.generation,reviewableRecovery.candidateId,runId);
   if(!owns()){
    void actionsRef.current.cancelCandidate(record.id,runId).catch(()=>{});
    if(candidateRunId.current===runId)candidateRunId.current=null;
    return;
   }
   if(next.native.id!==runId||next.native.sessionId!==record.id||next.native.sourceRevisionId!==record.sourceRevisionId||next.baseRevision!==record.revision)
    throw new Error('这条候选的来源或版本已变化，请重新打开核对。');
   setCandidateText(next.texts.join('\n\n'));setCandidate(next);setModeOpen(false);setDeleteOpen(false);
  }catch(e){if(owns())setError(errorMessage(e));if(candidateRunId.current===runId){candidateRunId.current=null;void actionsRef.current.cancelCandidate(record.id,runId).catch(()=>{});}}
  finally{busyRef.current=false;if(mounted.current&&run.current===generation)setBusy('');}
 }
 async function cancelCandidate(restoreFocus=false){const runId=candidateRunId.current;candidateRunId.current=null;const generation=++run.current;setCandidate(null);setBusy('');setNotice('');try{if(runId){await actions.cancelCandidate(record.id,runId);if(mounted.current&&run.current===generation)setNotice('候选已取消，当前版本保持不变。');}}catch(e){if(mounted.current&&run.current===generation){if(!candidateRunId.current)candidateRunId.current=runId;setError(errorMessage(e));}}finally{if(restoreFocus&&mounted.current&&run.current===generation)requestAnimationFrame(()=>focusInView(candidateTrigger.current));}}
 const stale=candidate!==null&&candidate.baseRevision!==record.revision;
 const candidateHints=candidate?.reviewIssues.map(issue=>issue==='valuesChanged'?'数字、单位或版本可能有变化':issue==='literalsChanged'?'引语或代码有变化':issue==='tenseChanged'?'现在或过去的状态可能有变化':issue==='confirmedTextChanged'?'有已确认内容未按原样保留':issue==='reviewRejected'?'全文复核仍有疑点，请核对后选择保留或修改':issue==='reviewUnavailable'?'全文复核未完成，请自行核对':'条件、否定或其他信息可能有变化')??[];
 const block=output?.blocks.find(b=>b.id===restoreBlock),item=source?.items.find(i=>i.id===restoreSource);
 const sourceText=item&&source?{id:item.id,text:item.text,revisionId:source.id}:undefined;
 const targetText=block&&output?{id:block.id,text:block.text,revisionId:output.id}:undefined;
 const restorePreview=buildRestorePreview(sourceText,targetText,sourceSelection,targetSelection);
 function chooseBlock(id:string){setRestoreBlock(id);setTargetSelection(null);}
 function chooseSource(id:string){setRestoreSource(id);const next=source?.items.find(i=>i.id===id);setSourceSelection(next&&source?captureRestoreSelection({id:next.id,text:next.text,revisionId:source.id},0,next.text.length):null);setTargetSelection(null);}
 function selectSource(textarea:HTMLTextAreaElement){setSourceSelection(sourceText?captureRestoreSelection(sourceText,textarea.selectionStart,textarea.selectionEnd):null);}
 function selectTarget(textarea:HTMLTextAreaElement){setTargetSelection(targetText?captureRestoreSelection(targetText,textarea.selectionStart,textarea.selectionEnd):null);}
 function toggleExtra(next:NonNullable<typeof extra>){
  if(compareOpen){setRestoreBlock('');setRestoreSource('');setSourceSelection(null);setTargetSelection(null);}
  setDeleteOpen(false);
  setExtra(extra===next?null:next);
 }
 function toggleComparison(){toggleExtra('compare');}
 const fullDiff=useMemo(()=>compareOpen?characterDiff(record.source.join('\n\n'),record.current.join('\n\n')):null,[compareOpen,record.source,record.current]);
 const showDiff=(segments:ReturnType<typeof characterDiff>['source'],className:string)=>segments.map((segment,i)=>segment.changed?<mark className={className} key={i}>{segment.text}</mark>:<Fragment key={i}>{segment.text}</Fragment>);
 const editTrigger=useRef<HTMLButtonElement>(null);
 const canSaveEdit=editing&&dirty&&!busy&&Boolean(editText.trim());
 function startEdit(){
  setSourceView(false);
  editBaseline.current=record;
  setEditText(record.current.join('\n\n'));
  setModeOpen(false);setDeleteOpen(false);setNotice('');setError('');
  setEditing(true);
  requestAnimationFrame(()=>focusInView(editor.current));
 }
 function cancelEdit(){
  setEditing(false);setError('');
  requestAnimationFrame(()=>focusInView(editTrigger.current));
 }
 function submitEdit(){
  if(!canSaveEdit)return;
  void perform('edit',saveEdit,'已保存修改，可在「版本与操作」中撤销。')
   .then(()=>requestAnimationFrame(()=>focusInView(editTrigger.current)))
   .catch(()=>{});
 }
 const duration=record.durationSec>0
  ? (record.durationSec>=60?`${Math.floor(record.durationSec/60)} 分 `:'')+`${record.durationSec%60} 秒`
  : '';
 return <section className="history-detail surface" aria-label={record.title} aria-busy={Boolean(busy)}>
  <header className="history-detail-header">
   <Button size="2" variant="ghost" onClick={()=>guarded(onBack)} className="history-back"><ArrowLeftIcon/>返回列表</Button>
   <div className="history-title-block">
    <div className="history-record-heading-row">
     <h2 ref={heading} className="history-record-heading" tabIndex={-1}>
      {editing?'编辑当前文本':showingOriginal?'识别稿':'当前文本'}
     </h2>
     <ModeBadge mode={record.mode} resolved={record.resolved} name={record.modeName} sourceState={record.sourceState} receipt={output?.writingReceipt}/>
    </div>
    <div className="history-record-date">
     <time><ClockIcon aria-hidden="true"/>{record.date} {record.time}</time>
     {duration && <span><TimerIcon aria-hidden="true"/>{duration}</span>}
     <span>{editing ? Array.from(editText.replace(/\s/g,'')).length : charCount} 字</span>
     {record.temporary && <span>临时结果，不保存正文</span>}
    </div>
   </div>
   {!editing&&<CopyAction record={record} sourceOnly={showingOriginal} label={showingOriginal&&output?'复制识别稿':'复制文本'}/>}
   {canSwitch&&!editing&&!correcting&&<div className="history-text-tabs" role="group" aria-label="查看版本">
    <button type="button" aria-pressed={!showingOriginal} onClick={()=>setSourceView(false)}>成稿</button>
    <button type="button" aria-pressed={showingOriginal} onClick={()=>setSourceView(true)}>识别稿</button>
   </div>}
  </header>
  <div className="history-reading-layout">
   <div className="history-current">
    {editing?<div className="history-edit-form">
     <TextArea ref={editor} aria-label="编辑当前文本" value={editText} onChange={e=>setEditText(e.target.value)}
      readOnly={Boolean(busy)} rows={12} aria-invalid={!editText.trim()} onKeyDown={event=>{
       if(hasPrimaryModifier(event)&&!event.shiftKey&&!event.altKey&&event.key.toLowerCase()==='s'&&!event.nativeEvent.isComposing){
        event.preventDefault();submitEdit();
       }
      }}/>
     <div className="history-panel-actions">
      {editText.trim()?<span className="muted">{primaryModifier} + S 保存</span>:<span role="alert" className="inline-error">结果不能为空。</span>}
      <Button variant="soft" color="gray" disabled={Boolean(busy)} onClick={cancelEdit}>取消修改</Button>
      <Button aria-keyshortcuts={primaryAria + "+S"} disabled={!canSaveEdit} loading={busy==='edit'} onClick={submitEdit}>保存修改</Button>
     </div>
    </div>:keyword?<HistoryReader key={String(showingOriginal)+record.revision} text={visibleText} keyword={keyword}
      other={showingOriginal?'成稿':'识别稿'}
      showOther={canSwitch&&!correcting&&(showingOriginal?matchesCurrent:matchesOriginal)?()=>setSourceView(!showingOriginal):undefined}/>
      :showingOriginal&&output?<div className="record-text">{record.source.map((text,i)=><p key={i}>{text}</p>)}</div>:<RecordText record={record}/>}
   </div>
  </div>
  {reviewableRecovery&&!candidate&&<section className="history-mode-panel" aria-label="核对整理候选"><h3 className="section-title">已有整理候选可核对</h3><p>对照完整识别稿，核对或编辑候选后保存为本地结果。</p><Button ref={recoveryTrigger} disabled={!desktop.available||Boolean(busy)||editing||correcting} loading={busy==='recoveryCandidate'} onClick={()=>void reviewRecovery()}>核对整理候选</Button></section>}
  {showingOriginal&&output&&<p className="history-original-note">识别稿只读，手动修改和纠正词条会作用于成稿。</p>}
  <div className="history-quick-actions">
   <Button ref={editTrigger} size="2" variant="soft" color="gray" disabled={Boolean(busy)||Boolean(candidate)||editing||correcting||!output} onClick={startEdit}><Pencil2Icon/>手动修改</Button>
   <Button ref={correctionTrigger} size="2" variant="soft" color="gray" disabled={Boolean(busy)||Boolean(candidate)||editing||correcting||!output} aria-expanded={correcting} aria-controls={correctionId} onClick={()=>{setCorrecting(true);setSourceView(false);setModeOpen(false);setDeleteOpen(false);setNotice('');setError('');}}><ReaderIcon/>纠正词条</Button>
   <Button ref={modeTrigger} size="2" variant="soft" disabled={rewriteDisabled} aria-expanded={modeOpen} aria-controls={panelId} onClick={()=>modeOpen?void closeMode():openMode()}>快捷改写{modeOpen?<ChevronUpIcon/>:<ChevronDownIcon/>}</Button>
   {!modeOpen&&output&&source?.complete&&!candidate&&!editing&&!correcting&&<div className="history-direct-rewrites" role="group" aria-label="常用改写指令">
    <p id={quickHintId}>{requiresConfirmation?'选择指令后，先核对识别稿与改写设置。':'点击指令，调用文字服务改写识别稿并预览。'}</p>
    {quickCommands.map(mode=><Button key={mode.id} size="2" variant="outline" disabled={rewriteDisabled||!desktop.available}
     aria-describedby={quickHintId} onClick={()=>quickRewrite(mode.id)}><ModeIcon mode={mode.id}/>{mode.name}</Button>)}
    {modes.length>0&&<DropdownMenu.Root>
     <DropdownMenu.Trigger>
      <Button size="2" variant="ghost" color="gray" disabled={rewriteDisabled||!desktop.available}>我的指令<ChevronDownIcon/></Button>
     </DropdownMenu.Trigger>
     <DropdownMenu.Content className="history-custom-menu" align="end" aria-label="我的指令">
      {modes.map(mode=><DropdownMenu.Item key={mode.id} onSelect={()=>openMode(mode.id)}>{mode.name}</DropdownMenu.Item>)}
     </DropdownMenu.Content>
    </DropdownMenu.Root>}
   </div>}
  </div>
  {correcting&&<div id={correctionId}><TermCorrectionPanel record={record} onClose={closeCorrection} onSaved={message=>{closeCorrection();setNotice(message);}}/></div>}
  {!modeOpen&&<>
   <p className="history-local-status" role="status">{busy==='candidate'?'正在生成候选…':busy==='recoveryCandidate'?'正在读取已有候选…':busy?'正在保存…':notice}</p>
   {error&&<p className="inline-error" role="alert">{error}</p>}
  </>}
  {modeOpen&&<section id={panelId} className="history-mode-panel history-rewrite" aria-labelledby={`${panelId}-title`}
    onKeyDown={event=>{
     if(event.key!=='Escape'||event.nativeEvent.isComposing||event.defaultPrevented||
       (event.target as Element).closest('input,textarea,[role="listbox"]')||document.querySelector('[role="listbox"]'))return;
     event.preventDefault();event.stopPropagation();void closeMode();
    }}>
   <h3 id={`${panelId}-title`} ref={modeHeading} tabIndex={-1} className="section-title">选择改写指令</h3>
   <ModeSelector value={draftMode} initialMode={record.mode} onChange={setDraftMode} disabled={Boolean(busy)} label="本条改写指令"/>
   {record.modified&&<p className="history-rewrite-note">改写以识别稿为准，成稿中的修改不会自动带入。请核对后再保存。</p>}
   {source&&<ConfirmedContextEditor key={source.id} source={source} value={confirmedContext} onChange={setConfirmedContext} disabled={Boolean(busy)}/>}
   {error&&<p className="inline-error" role="alert">{error}</p>}
   <div className="history-rewrite-footer">
    <span ref={rewriteStatus} role="status" tabIndex={-1}>{busy==='candidate'?'正在生成候选…':'调用文字服务改写识别稿，保存后才更新这条记录。'}</span>
    <div className="history-panel-actions">
     <Button variant="ghost" color="gray" onClick={()=>void closeMode()}>取消</Button>
     <Button loading={busy==='candidate'} disabled={!desktop.available||Boolean(busy)||missingMode||!source?.complete} onClick={()=>void generate(draftMode,confirmedContext)}>生成候选</Button>
    </div>
   </div>
  </section>}
  {candidate&&<section className="history-candidate" aria-labelledby={candidateId}>
   <div className="history-section-topline"><h3 ref={candidateHeading} tabIndex={-1} className="section-title" id={candidateId}>新候选</h3><ModeBadge mode={candidate.mode} resolved={candidate.resolved} name={candidate.modeName} sourceState="model" receipt={candidate.native.writingReceipt}/></div>
   <p className="history-secondary">先核对改动，再保存你想保留的内容。</p>
   {candidateHints.length>0&&<div className="candidate-review-note" role="status"><InfoCircledIcon/><p>生成稿提示：{candidateHints.join('；')}。可保留原文或直接编辑后保存。</p></div>}
   {candidate.native.writingReceipt&&!candidate.native.rewriteFallback&&<WritingReference receipt={candidate.native.writingReceipt}/>}
   {candidate.native.confirmedContext&&<ConfirmationSummary context={candidate.native.confirmedContext}/>}
   <CandidateComparison key={candidate.native.id} baseline={candidateBaseline} generated={candidate.texts.join('\n\n')} value={candidateText} onChange={setCandidateText} disabled={Boolean(busy)}/>
   {candidateHints.length>0&&<details className="candidate-source-reference"><summary>查看识别稿</summary><p>{record.source.join('\n\n')}</p></details>}
   <p className="history-candidate-warning">保存后更新这条记录，可撤销。其他应用中的文字需重新复制。</p>
   {stale&&<div className="candidate-review-note" role="status"><InfoCircledIcon/><p>当前版本已变化。你的草稿仍可编辑；重新生成后再保存。</p></div>}
   <div className="history-panel-actions"><Button variant="ghost" color="gray" disabled={Boolean(busy)} onClick={()=>void cancelCandidate(true)}>取消候选</Button>{stale&&<Button variant="soft" disabled={Boolean(busy)} onClick={()=>void generate(candidate.mode,confirmedContext)}>重新生成</Button>}<Button aria-label="保存这个版本" loading={busy==='adopt'} disabled={stale||Boolean(busy)||editing||correcting||!candidateText.trim()||Array.from(candidateText).length>80_000} onClick={()=>void perform('adopt',saveCandidate,'已保存你的选择，可撤销。').catch(()=>{})}>保存这个版本</Button></div>
  </section>}
  {!output&&source?.complete&&<div className="history-mode-panel"><p>整理未完成，完整识别稿仍可使用。</p><Button disabled={Boolean(busy)||Boolean(candidate)} onClick={()=>void perform('source',async()=>{const saved=await desktop.command<HistoryReceipt>('result.useSource',{resultId:record.id,sessionId:record.id,expectedGeneration:record.detail?.session.generation,sourceRevisionId:source.id});desktop.acceptDetail(saved);await desktop.refresh();},'已采用识别稿，请核对后复制。').catch(()=>{})}>使用识别稿</Button></div>}
  <div ref={secondaryActions} className="history-secondary-actions" role="group" aria-label="对照与记录信息">
   <Button size="2" variant="ghost" color="gray" className="history-compare-toggle" aria-expanded={compareOpen} aria-controls={compareId} onClick={toggleComparison}>
    <ReaderIcon/>对照识别稿{compareOpen?<ChevronUpIcon/>:<ChevronDownIcon/>}
   </Button>
   {reference&&!referenceCleared&&<Button size="2" variant="ghost" color="gray" aria-expanded={extra==='reference'} aria-controls={referenceId} onClick={()=>toggleExtra('reference')}>
    <InfoCircledIcon/>个性化参考{extra==='reference'?<ChevronUpIcon/>:<ChevronDownIcon/>}
   </Button>}
   <Button size="2" variant="ghost" color="gray" aria-expanded={extra==='versions'} aria-controls={versionsId} onClick={()=>toggleExtra('versions')}>
    <ClockIcon/>版本与操作{extra==='versions'?<ChevronUpIcon/>:<ChevronDownIcon/>}
   </Button>
  </div>
  {referenceCleared&&<p className="personalization-caption">参考详情已清除。</p>}
  {reference&&!referenceCleared&&extra==='reference'&&<section id={referenceId} className="history-reference-panel">
   <h3 className="section-title">本次个性化参考 · v{reference.version}</h3>
   <PersonalizationReference inline reference={reference}/>
  </section>}
  {extra==='versions'&&<section id={versionsId} className="history-more">
   <aside className="history-tools" aria-label="本条记录操作"><div className="history-tool-group"><h3 className="history-tool-label">成稿指令</h3><ModeBadge mode={record.mode} resolved={record.resolved} name={record.modeName} sourceState={record.sourceState} receipt={output?.writingReceipt}/>{output?.writingReceipt&&!output.rewriteFallback&&record.sourceState!=='source'&&<WritingReference receipt={output.writingReceipt}/>} {record.modeInstructions&&<details className="history-mode-snapshot"><summary>{record.sourceState==='model'?'本次使用的规则':'本次配置的规则'} · v{record.modeVersion}</summary><p>{record.modeInstructions}</p></details>}
   </div>
   <div className="history-tool-group history-version-tools">
    <h3 className="history-tool-label">本地版本</h3>
    <span className="history-version-summary">{record.change||'初始版本'}</span>
    <Button size="2" variant="ghost" disabled={!record.undoAvailable||Boolean(busy)||Boolean(candidate)||editing||correcting} onClick={()=>void perform('undo',()=>actions.undo(record),'已撤销上次本地修改。').catch(()=>{})}><ResetIcon/>撤销上次修改</Button>
    {!record.temporary&&<Button ref={deleteTrigger} size="2" variant="ghost" color="gray" disabled={Boolean(busy)||Boolean(candidate)||editing||correcting} aria-expanded={deleteOpen} aria-controls={deleteId} onClick={()=>{setModeOpen(false);setDeleteOpen(!deleteOpen);}}><TrashIcon/>删除记录</Button>}
   </div></aside>
  {output?.confirmedContext&&<ConfirmationSummary context={output.confirmedContext}/>}
  {deleteOpen&&<section id={deleteId} className="history-mode-panel history-delete-panel" aria-labelledby={`${deleteId}-title`}><h3 id={`${deleteId}-title`} ref={deleteHeading} tabIndex={-1} className="section-title">删除这条口述？</h3><p className="history-secondary">将删除这条记录的正文与版本，今日使用量不会扣除。</p><div className="history-panel-actions"><Button variant="soft" color="gray" disabled={Boolean(busy)} onClick={closeDelete}>保留</Button><Button color="red" disabled={Boolean(busy)} onClick={()=>void perform('delete',async()=>{await actions.remove(record.id);onBack();},'').catch(()=>{})}>删除记录</Button></div></section>}
  </section>}
  {fullDiff&&<section id={compareId} className="history-comparison">
   <h3 className="section-title">识别稿与当前文本</h3>
   <p className="history-secondary">高亮处是文字差异，请根据原意核对。{fullDiff.granularity==='whole'&&'文本较长或改动较多，已整体标色，不表示每个字都被改动。'}</p>
   <div className="history-sentence-texts history-full-comparison">
    <div className="history-sentence-line"><span><i className="history-source-swatch"/>识别稿</span><p>{showDiff(fullDiff.source,'history-source-diff')}</p></div>
    <div className="history-sentence-line"><span><i className="history-current-swatch"/>当前文本</span><p>{showDiff(fullDiff.current,'history-current-diff')}</p></div>
   </div>
   {output&&source&&<div className="history-restore-form"><h3 className="section-title">恢复选定内容</h3><p className="history-secondary">选取识别稿中的文字，再在当前文本里点击插入位置或划选替换范围。确认后只修改本地结果。</p>
    <div className="history-sentence-texts"><div><label htmlFor="restore-source">识别来源</label><Select.Root value={restoreSource} onValueChange={chooseSource} disabled={Boolean(busy)||Boolean(candidate)||editing||correcting}><Select.Trigger id="restore-source" placeholder="选择识别段" aria-label="选择识别来源"/><Select.Content>{source.items.map((i,n)=><Select.Item key={i.id} value={i.id}>第 {n+1} 段 · {i.text.slice(0,32)}</Select.Item>)}</Select.Content></Select.Root>{item&&<><TextArea key={`${source.id}:${item.id}`} aria-label="选择识别稿中的恢复范围" value={item.text} readOnly disabled={Boolean(busy)||Boolean(candidate)||editing||correcting} rows={5} onSelect={e=>selectSource(e.currentTarget)} onPointerUp={e=>selectSource(e.currentTarget)} onKeyUp={e=>selectSource(e.currentTarget)}/><p className="history-secondary" role="status">{sourceSelection&&sourceSelection.range.end>sourceSelection.range.start?`已选来源 ${sourceSelection.range.end-sourceSelection.range.start} 字，可划选更小范围。`:'请在识别稿中划选要恢复的文字。'}</p></>}</div>
     <div><label htmlFor="restore-target">当前结果位置</label><Select.Root value={restoreBlock} onValueChange={chooseBlock} disabled={Boolean(busy)||Boolean(candidate)||editing||correcting}><Select.Trigger id="restore-target" placeholder="选择结果段" aria-label="选择恢复目标"/><Select.Content>{output.blocks.map((b,n)=><Select.Item key={b.id} value={b.id}>第 {n+1} 段 · {b.text.slice(0,32)}</Select.Item>)}</Select.Content></Select.Root>{block&&<><TextArea key={`${output.id}:${block.id}`} aria-label="选择当前文本中的插入或替换位置" value={block.text} readOnly disabled={Boolean(busy)||Boolean(candidate)||editing||correcting} rows={5} onSelect={e=>selectTarget(e.currentTarget)} onPointerUp={e=>selectTarget(e.currentTarget)} onKeyUp={e=>selectTarget(e.currentTarget)}/><p className="history-secondary" role="status">{targetSelection?targetSelection.range.start===targetSelection.range.end?'将在当前光标处插入，不替换其他文字。':`已选目标 ${targetSelection.range.end-targetSelection.range.start} 字，将仅替换这部分。`:'请在此文本中点击插入位置，或划选要替换的文字。'}</p></>}</div></div>
    {restorePreview&&<div className="history-restore-preview"><strong>{restorePreview.kind==='insert'?'插入后的目标段预览':'替换后的目标段预览'}</strong><p>{restorePreview.text}</p><Button disabled={Boolean(busy)||editing||correcting||restorePreview.text===block?.text} onClick={()=>{const patch=restorePreview.patch;void perform('restore',async()=>{await actions.restore(record,patch);setRestoreBlock('');setRestoreSource('');setSourceSelection(null);setTargetSelection(null);},'已恢复所选内容，其他文字保持不变，可撤销。').catch(()=>{});}}>{restorePreview.kind==='insert'?'确认插入这部分':'确认替换这部分'}</Button></div>}
   </div>}
  </section>}
 </section>;
}
