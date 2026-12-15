// Synthetic delivery receipts only: no native target, clipboard, microphone, or model.
import assert from 'node:assert/strict';
import {readFile,writeFile,mkdir} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {pathToFileURL,fileURLToPath} from 'node:url';
import ts from '../app/node_modules/typescript/lib/typescript.js';
const root=fileURLToPath(new URL('../',import.meta.url)),out=root+'/.validation/delivery';
await mkdir(out,{recursive:true});
const source=await readFile(root+'/app/src/services/deliveryFeedback.ts','utf8');
await writeFile(out+'/delivery-feedback-check.mjs',ts.transpileModule(source,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText);
const {deliveryFeedback}=await import(pathToFileURL(out+'/delivery-feedback-check.mjs'));
const presenterSource=await readFile(root+'/app/src/services/recorderPresentation.ts','utf8');
await writeFile(out+'/recorder-presentation-check.mjs',ts.transpileModule(presenterSource,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText.replace("'./deliveryFeedback'","'./delivery-feedback-check.mjs'"));
const {recorderPresentation}=await import(pathToFileURL(out+'/recorder-presentation-check.mjs'));

const tests=[],session=(state,deliveryState,deliveryFailureReason)=>({sessionId:'synthetic-result',generation:1,state,deliveryState,deliveryFailureReason,workerReleased:true});
const test=async(name,run)=>{try{await run();tests.push({name,status:'PASS'});}catch(error){tests.push({name,status:'FAIL',error:String(error)});}};
await test('Processing stages explain recognition, editing and review while keeping source copy available',()=>{
 for(const [processingStage,label] of [['generation','正在整理'],['review','正在核对内容'],['repair','正在修整表达'],['finalReview','正在核对成稿'],['recoveryGeneration','正在重新整理']]){
  const view=recorderPresentation({...session('rewriting'),processingStage,canCopyRecovery:true});
  assert.equal(view.label,label);assert.equal(view.primary,'copyRecovery');assert.equal(view.showResult,true);assert.equal(view.close,'cancel');
  assert.match(view.message,/复制后.*不会自动输入.*继续/);
 }
 assert.equal(recorderPresentation(session('finalizingAsr')).label,'正在完成识别');
 assert.equal(recorderPresentation({...session('delivering'),canCopyRecovery:true}).primary,null);
 const capped=recorderPresentation({...session('ready'),recordingLimitRemainingMs:0});assert.equal(capped.primary,'openResult');assert.match(capped.message,/时长上限/);
});
await test('Ready without receipt is not reported as pasted or failed',()=>{
 assert.equal(deliveryFeedback(null),null);
 assert.equal(deliveryFeedback(session('ready')),null);
});
await test('Raw fallback remains visible as unfinished cleanup even after input dispatch',()=>{
 for(const rewriteFallback of ['timeout','serviceUnavailable','invalidOutput','meaningRisk']){
  const feedback=deliveryFeedback({...session('ready','unconfirmed','inputDispatchedUnconfirmed'),rewriteFallback});
  assert.equal(feedback.title,'整理未完成');assert.equal(feedback.warning,true);
  assert.equal(feedback.canCopyOutput,true);assert.equal(feedback.canViewOutput,true);
  assert.match(feedback.message,/尝试输入识别原文/);assert.doesNotMatch(feedback.message,/已成功/);
 }
});
await test('Recovered cleanup displays the available edited result and preserves delivery status',()=>{
 for(const kind of ['automaticRewrite','reviewedDraft','basicCleanup']){
  const ready={...session('ready','unconfirmed','inputDispatchedUnconfirmed'),rewriteRecovery:{kind,cause:'timeout'}};
  const feedback=deliveryFeedback(ready);
  assert.equal(feedback.warning,false);
  assert.equal(feedback.canViewOutput,true);
  assert.doesNotMatch(feedback.message,/识别原文|整理未完成/);
  if(kind==='automaticRewrite'){
   assert.equal(feedback.title,'已完成自动整理');
   assert.match(feedback.message,/兜底自动整理/);
  }
  const presentation=recorderPresentation(ready);
  assert.equal(presentation.state,'settled');
  assert.equal(presentation.primary,'openResult');
  assert.equal(presentation.showResult,true);
  const partial=deliveryFeedback({...ready,deliveryFailureReason:'partialInputUnconfirmed'});
  assert.equal(partial.warning,true);assert.equal(partial.title,'自动输入未完整');
 }
});
await test('Historical receipt fields do not create current delivery feedback during recording or failed ASR',()=>{
 for(const phase of ['starting','recording','finalizingAsr','rewriting','failed','incomplete','cancelled'])assert.equal(deliveryFeedback(session(phase,'skipped','targetUnavailableAtStop')),null);
});
await test('Every stable failure reason gives an actionable visible explanation and permits final-output copy and viewing',()=>{
 const codes={targetUnavailableAtStop:'输入的位置',targetHigherIntegrity:'管理员权限',targetChangedBeforeDelivery:'位置已改变',modifiersNotReleased:'尚未松开',clipboardUnavailable:'剪贴板',nativeDispatchFailed:'先核对',deliveryLedgerUnavailable:'准备'};
 for(const [code,words] of Object.entries(codes)){
  const feedback=deliveryFeedback(session('ready',code==='nativeDispatchFailed'?'failed':'skipped',code));
  assert(feedback.warning&&feedback.canCopyOutput&&feedback.canViewOutput);assert(feedback.message.includes(words));assert(feedback.message.includes('成稿已保留'));assert(!feedback.message.includes(code));
 }
});
await test('Stop target diagnostics distinguish lost focus, unsupported fields and slow inspection without exposing codes',()=>{
 const codes={stopAnchorUnavailable:'输入窗口',stopFocusChanged:'位置已改变',targetNotEditable:'文本输入框',targetCapabilityUnsupported:'无法确认光标',targetInspectionTimeout:'响应较慢'};
 for(const [code,words] of Object.entries(codes)){
  const feedback=deliveryFeedback(session('ready','skipped',code));
  assert(feedback.warning&&feedback.canCopyOutput&&feedback.canViewOutput);
  assert(feedback.message.includes(words),`${code} needs a specific explanation`);
  assert(feedback.message.includes('成稿已保留'));
  assert(!feedback.message.includes(code));
 }
});
await test('Interaction veto and unavailable observer explain recovery without adding a user mode',()=>{
 for(const [reason,words] of [['inputActivityChanged','点击、滚动或键盘'],['inputActivityUnavailable','未能确认输入状态'],['compatibilityTargetChanged','窗口或键鼠']]){
  const feedback=deliveryFeedback(session('ready','skipped',reason));
  assert(feedback.warning&&feedback.canCopyOutput&&feedback.canViewOutput);
  assert(feedback.message.includes(words));assert(!feedback.message.includes(reason));
 }
});
await test('Unknown future failure reasons remain readable without showing internal codes',()=>{
 for(const state of ['skipped','failed']){
  const feedback=deliveryFeedback(session('ready',state,'opaque_future_reason'));
  assert(feedback.warning&&feedback.canCopyOutput&&feedback.canViewOutput);assert(!feedback.message.includes('opaque_future_reason'));
 }
});
await test('Native dispatch allows viewing without copying or claiming insertion success',()=>{
 const feedback=deliveryFeedback(session('ready','unconfirmed'));
 assert.equal(feedback.title,'输入已派发');assert(!feedback.warning&&!feedback.canCopyOutput&&feedback.canViewOutput);assert(feedback.message.includes('不会自动重复输入'));
 assert(!/已粘贴|已成功输入|目标已收到|已插入/.test(feedback.title+feedback.message));
});
await test('Partial input dispatch remains an actionable exception without implying a successful paste',()=>{
 const feedback=deliveryFeedback(session('ready','unconfirmed','partialInputUnconfirmed'));
 assert(feedback.warning&&feedback.canCopyOutput&&feedback.canViewOutput);
 assert(feedback.message.includes('先核对')&&!/已粘贴|已成功输入|目标已收到|已插入/.test(feedback.title+feedback.message));
});
await test('Prepared and dispatched stages do not invite competing clipboard copy or result navigation',()=>{
 for(const state of ['prepared','dispatched']){
  const feedback=deliveryFeedback(session('ready',state));assert(!feedback.warning&&!feedback.canCopyOutput&&!feedback.canViewOutput);assert(feedback.message.includes('正在发送'));
 }
});
await test('Confirmed and future unknown receipts do not imply a new copy, retry or view action',()=>{
 for(const state of ['confirmed','future_receipt'])assert.equal(deliveryFeedback(session('ready',state)),null);
});
await test('Higher-integrity target explains manual copy and viewing without elevation or automatic retries',()=>{
 const feedback=deliveryFeedback(session('ready','skipped','targetHigherIntegrity'));
 assert(feedback.warning&&feedback.canCopyOutput&&feedback.canViewOutput);
 assert(feedback.message.includes('本次未自动输入')&&feedback.message.includes('手动粘贴'));
 assert(!/自动提权|以管理员身份运行|重试自动输入|自动重试|再次发送|重新发送/.test(feedback.title+feedback.message));
});

// Exercise the real recorder render and button handler with synthetic hooks and
// a command spy. No React effects, DOM, app window, clipboard or audio is started.
const recorderSource=await readFile(root+'/app/src/windows/RecorderWindow.tsx','utf8');
const modesSource=await readFile(root+'/app/src/modes.ts','utf8');
await writeFile(out+'/modes-check.mjs',ts.transpileModule(modesSource,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText);
const stubsPath=out+'/recorder-test-stubs.mjs';
await writeFile(stubsPath,`
let desktop;
export const setDesktop=value=>{desktop=value;};
export const useDesktop=()=>desktop;
export const useCallback=callback=>callback;
export const useEffect=()=>{};
let frame;
export const keepState=component=>{
 const slots=[];
 return props=>{frame={slots,index:0};try{return component(props);}finally{frame=null;}};
};
export const useRef=current=>frame?(frame.slots[frame.index++]??={current}):{current};
export const useState=initial=>{
 const init=()=>typeof initial==='function'?initial():initial;
 if(!frame)return [init(),()=>{}];
 const slots=frame.slots,index=frame.index++;
 if(!(index in slots))slots[index]=init();
 return [slots[index],value=>{slots[index]=typeof value==='function'?value(slots[index]):value;}];
};
export const useModes=()=>({label:value=>value,modes:[]});
export const useRecorderSize=()=>({error:'',menuReady:true});
export const errorMessage=error=>String(error);
export const fromModeId=value=>value,toModeId=value=>value,builtinModes=[];
export const isPersonalMode=()=>false,scenarioOptions=()=>[];
export const Button='button',Popover={Root:'popoverRoot',Trigger:'popoverTrigger',Content:'popoverContent'};
export const CheckCircledIcon='done',CircleBackslashIcon='cancelled',ClockIcon='clock',InfoCircledIcon='info';
export const CheckIcon='check',ChevronDownIcon='chevron',Cross2Icon='cross',ExclamationTriangleIcon='warning',ModeIcon='mode';
export const RecorderModeMenu='modeMenu',CaptionStrip='caption',RecorderWaveform='waveform',fragment='fragment',Fragment='fragment';
export const element=(type,props,...children)=>({type,props:{...props,children:children.length===1?children[0]:children}});
`);
const imports=new Map([
 ['../services/recorderPresentation',pathToFileURL(out+'/recorder-presentation-check.mjs').href],
 ['../services/deliveryFeedback',pathToFileURL(out+'/delivery-feedback-check.mjs').href],
 ['../modes',pathToFileURL(out+'/modes-check.mjs').href],
 ...['react','@radix-ui/themes','@radix-ui/react-icons','../services/DesktopProvider','../hooks/useModes','../components/ui','../model','../services/bridge','./useRecorderSize','./CaptionStrip','./RecorderWaveform','./RecorderModeMenu'].map(name=>[name,pathToFileURL(stubsPath).href]),
]);
const replaceImports=context=>node=>ts.visitNode(node,function visit(current){
 if(ts.isImportDeclaration(current)&&ts.isStringLiteral(current.moduleSpecifier)){
  const name=current.moduleSpecifier.text;
  if(current.importClause?.isTypeOnly||name.endsWith('.css'))return undefined;
  const replacement=imports.get(name);assert(replacement,`Unregistered recorder test dependency: ${name}`);
  return ts.factory.updateImportDeclaration(current,current.modifiers,current.importClause,ts.factory.createStringLiteral(replacement),current.attributes);
 }
 return ts.visitEachChild(current,visit,context);
});
const recorderOutput=ts.transpileModule(recorderSource,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext,jsx:ts.JsxEmit.React,jsxFactory:'element',jsxFragmentFactory:'fragment'},transformers:{before:[replaceImports]}}).outputText;
await writeFile(out+'/recorder-check.mjs',`import {element,fragment} from ${JSON.stringify(pathToFileURL(stubsPath).href)};\n`+recorderOutput);
const {RecorderWindow}=await import(pathToFileURL(out+'/recorder-check.mjs'));
const {setDesktop,keepState}=await import(pathToFileURL(stubsPath));
const copyButtons=(tree)=>{
 const found=[];
 const visit=node=>{if(Array.isArray(node))return node.forEach(visit);if(!node||typeof node!=='object')return;if(node.type==='button'&&['复制文字','复制已有文字'].includes(node.props.children))found.push(node);visit(node.props?.children);};
 visit(tree);return found;
};
const renderRecorder=(deliveryState,{available=true,reject=false,extra={}}={})=>{
 const calls=[];
 setDesktop({available,session:{...session('ready',deliveryState),...extra},modes:[],recorderModeRequest:null,error:'',command:async(name,payload)=>{calls.push({name,payload});if(reject)throw new Error('synthetic navigation failure');}});
 return {buttons:copyButtons(RecorderWindow()),calls};
};
await test('Unconfirmed recorder never asks to open main or repeats delivery',()=>{
 const {buttons,calls}=renderRecorder('unconfirmed');assert.equal(buttons.length,0);assert.equal(calls.length,0);
});
await test('Unsent result offers inline copy without navigating or retrying paste',async()=>{
 for(const state of ['skipped','failed']){
  const {buttons,calls}=renderRecorder(state);assert.equal(buttons.length,1);assert.equal(buttons[0].props.disabled,false);
  buttons[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls,[{name:'result.copy',payload:{sessionId:'synthetic-result',expectedGeneration:1}}]);
 }
});
await test('Pending dispatch exposes no competing copy and browser copy is disabled',()=>{
 for(const state of ['prepared','dispatched'])assert.equal(renderRecorder(state).buttons.length,0);
 assert.equal(renderRecorder('skipped',{available:false}).buttons[0].props.disabled,true);
 assert.equal(renderRecorder('skipped',{extra:{workerReleased:false}}).buttons.length,0);
});
await test('Copy failure never opens a panel or retries input',async()=>{
 const {buttons,calls}=renderRecorder('skipped',{reject:true});buttons[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
 assert.equal(calls.length,1);assert.equal(calls[0].name,'result.copy');
});
await test('Incomplete ASR can copy recovery directly without claiming a complete result',async()=>{
 const {buttons,calls}=renderRecorder(null,{extra:{state:'incomplete',error:'识别未完整',canCopyRecovery:true,recoverableContentId:'synthetic-result'}});
 assert.equal(buttons.length,1);assert.equal(buttons[0].props.children,'复制已有文字');
 buttons[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls,[{name:'recoverable.copy',payload:{sessionId:'synthetic-result',expectedGeneration:1,recoverableContentId:'synthetic-result'}}]);
});
await test('Fallback is disclosed independently of actual native delivery outcome',()=>{
 for(const reason of ['timeout','serviceUnavailable','invalidOutput','meaningRisk']){
  for(const state of ['prepared','unconfirmed','skipped']){
   const feedback=deliveryFeedback({...session('ready',state),rewriteFallback:reason});
   assert(/已使用识别稿|已尝试输入识别原文/.test(feedback.message));assert(!/已成功输入|已粘贴/.test(feedback.message));
  }
 }
});

// Render the actual main-window recovery component using the same synthetic
// hooks. Quiet completion is a presentation choice, never a native retry.
const recoverySource=await readFile(root+'/app/src/components/SessionRecovery.tsx','utf8');
const recoveryOutput=ts.transpileModule(recoverySource,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext,jsx:ts.JsxEmit.React,jsxFactory:'element',jsxFragmentFactory:'fragment'},transformers:{before:[replaceImports]}}).outputText;
await writeFile(out+'/session-recovery-check.mjs',`import {element,fragment} from ${JSON.stringify(pathToFileURL(stubsPath).href)};\n`+recoveryOutput);
const {SessionRecovery}=await import(pathToFileURL(out+'/session-recovery-check.mjs'));
const nodes=(tree,predicate)=>{
 const found=[];
 const visit=node=>{if(Array.isArray(node))return node.forEach(visit);if(!node||typeof node!=='object')return;if(predicate(node))found.push(node);visit(node.props?.children);};
 visit(tree);return found;
};
const renderRecovery=(live)=>{
 const calls=[],opened=[];
 setDesktop({session:live,command:async(name,payload)=>calls.push({name,payload}),refresh:async()=>calls.push({name:'state.snapshot'})});
 return {tree:SessionRecovery({onOpen:id=>opened.push(id)}),calls,opened};
};
await test('Rejected recovery candidate action only opens its record and leaves generation to an explicit review',()=>{
 const live={...session('failed'),sourceRevisionId:'source-r1',recoveryCandidateId:'draft-r1',error:'自动检查未通过'};
 const {tree,calls,opened}=renderRecovery(live),button=nodes(tree,node=>node.type==='button'&&node.props.children==='查看整理候选')[0];
 assert(button);assert.deepEqual(calls,[]);assert.deepEqual(opened,[]);button.props.onClick();assert.deepEqual(opened,['synthetic-result']);assert.deepEqual(calls,[]);
 assert.equal(nodes(tree,node=>node.type==='p'&&node.props.children===live.error).length,1);
 for(const change of [{workerReleased:false},{recoveryCandidateId:null},{sourceRevisionId:null},{state:'rewriting'},{state:'ready'}]){
  assert.equal(nodes(renderRecovery({...live,...change}).tree,node=>node.type==='button'&&node.props.children==='查看整理候选').length,0);
 }
});
await test('Pending cloud retry does not block an independent explicit source copy',async()=>{
 const calls=[];let release;
 const cloud=new Promise(resolve=>{release=resolve;});
 setDesktop({session:{...session('failed'),error:'整理未完成',canRetryRewrite:true,canCopyRecovery:true},
  command:async(name,payload)=>{calls.push({name,payload});if(name==='rewrite.retry')await cloud;return {automaticDeliveryRevoked:name==='recoverable.copy'};},
  refresh:async()=>calls.push({name:'state.snapshot'})});
 const tree=SessionRecovery({onOpen:()=>{}});
 nodes(tree,node=>node.type==='button'&&node.props.children==='重试整理')[0].props.onClick();
 await new Promise(resolve=>setImmediate(resolve));assert.deepEqual(calls.map(call=>call.name),['rewrite.retry']);
 nodes(tree,node=>node.type==='button'&&node.props.children==='复制已有文字')[0].props.onClick();
 await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls.map(call=>call.name),['rewrite.retry','recoverable.copy']);
 assert.equal(calls[1].payload.sessionId,'synthetic-result');assert.equal(calls[1].payload.expectedGeneration,1);
 release();await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls.map(call=>call.name),['rewrite.retry','recoverable.copy','state.snapshot']);
});
await test('Main window stays quiet after normal delivery without clearing results, navigating, or retrying',()=>{
 for(const state of [undefined,'prepared','dispatched','unconfirmed','confirmed']){
  for(const extra of [{},{rewriteFallback:'timeout'}]){
   const {tree,calls,opened}=renderRecovery({...session('ready',state,state==='unconfirmed'?'inputDispatchedUnconfirmed':undefined),...extra});
   if(!['prepared','dispatched'].includes(state)&&extra.rewriteFallback){
    assert(tree);assert.equal(nodes(tree,node=>node.type==='h2').length,1);
   }else assert.equal(tree,null);
   assert.deepEqual(calls,[]);assert.deepEqual(opened,[]);
  }
 }
});
await test('Failed or partial delivery retains explicit copy and history actions without automatic side effects',async()=>{
 for(const [state,reason] of [['skipped','targetUnavailableAtStop'],['failed','nativeDispatchFailed'],['unconfirmed','partialInputUnconfirmed']]){
  const {tree,calls,opened}=renderRecovery(session('ready',state,reason));
  assert(tree);assert.deepEqual(calls,[]);assert.deepEqual(opened,[]);
  const copy=nodes(tree,node=>node.type==='button'&&node.props.children==='复制成稿');
  const view=nodes(tree,node=>node.type==='button'&&node.props.children==='查看成稿');
  assert.equal(copy.length,1);assert.equal(view.length,1);
  copy[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls.map(call=>call.name),['result.copy']);
  assert.deepEqual(opened,[]);
  view[0].props.onClick();assert.deepEqual(opened,['synthetic-result']);
 }
});
await test('A scoped successful retry or source adoption leaves explicit copy, view and dismiss actions only',async()=>{
 for(const kind of ['retry','source']){
  const component=keepState(SessionRecovery),calls=[],opened=[];let dismissed=false;
  setDesktop({session:session('ready'),recoveredResult:kind,
   dismissRecoveredResult:()=>{dismissed=true;},
   command:async(name,payload)=>{calls.push({name,payload});return {copied:true};},
   refresh:async()=>calls.push({name:'state.snapshot'})});
  const render=()=>component({onOpen:id=>opened.push(id)});
  const button=(tree,label)=>nodes(tree,node=>node.type==='button'&&node.props.children===label)[0];
  const tree=render();assert.deepEqual(calls,[]);assert.deepEqual(opened,[]);
  const noun=kind==='source'?'识别稿':'成稿';
  button(tree,'复制'+noun).props.onClick();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls.map(c=>c.name),['result.copy']);
  assert.equal(calls[0].payload.sessionId,'synthetic-result');
  assert.equal(calls[0].payload.expectedGeneration,1);
  const updated=render();
  assert(nodes(updated,node=>node.type==='p'&&/已复制/.test(node.props.children)).length);
  button(updated,'查看'+noun).props.onClick();assert.deepEqual(opened,['synthetic-result']);
  button(updated,'收起提示').props.onClick();assert(dismissed);
  assert.equal(calls.length,1);
 }
});
await test('An early copy receipt never labels a later output copied, including a delayed source reply',async()=>{
 for(const delayed of [false,true]){
  const component=keepState(RecorderWindow),calls=[];let complete;
  const pending=new Promise(resolve=>{complete=resolve;});
  const render=live=>{
   setDesktop({available:true,error:'',session:live,command:async name=>{calls.push(name);return name==='recoverable.copy'?pending:{copied:true};}});
   return component();
  };
  const original={...session('rewriting'),canCopyRecovery:true,sourceRevisionId:'s1'};
  const final={...session('ready','failed'),sourceRevisionId:'s1'};
  copyButtons(render(original))[0].props.onClick();
  if(delayed)render(final);
  complete({copied:true,automaticDeliveryRevoked:true});await new Promise(resolve=>setImmediate(resolve));
  if(!delayed)assert.equal(nodes(render(original),node=>node.props.className==='recorder-copy-notice').length,1);
  const result=render(final);
  assert.equal(nodes(result,node=>node.props.className==='recorder-copy-notice').length,0);
  const copy=copyButtons(result)[0];assert.equal(copy.props.children,'复制文字');
  copy.props.onClick();await new Promise(resolve=>setImmediate(resolve));
  assert.equal(nodes(render(final),node=>node.type==='button'&&node.props.children==='已复制').length,1);
  assert.deepEqual(calls,['recoverable.copy','result.copy']);
 }
});
await test('Pending cancellation never offers a second cancel, recovery action or competing copy',()=>{
 for(const phase of ['recording','failed','incomplete','rewriting']){
  const {tree,calls}=renderRecovery({...session(phase),cancelPending:true,canRetryRewrite:true,canCopyRecovery:true});
  assert(tree);assert.equal(nodes(tree,node=>node.type==='button').length,0);
  assert.deepEqual(calls,[]);
 }
});
await test('Failed final rewrite exposes one retry outside collapsed recovery details and sends only the scoped rewrite command',async()=>{
 const {tree,calls,opened}=renderRecovery({...session('failed'),error:'最终整理未完成',canRetryRewrite:true,workerReleased:true});
 const retries=nodes(tree,node=>node.type==='button'&&node.props.children==='重试整理');
 assert.equal(retries.length,1);
 for(const details of nodes(tree,node=>node.type==='details'))assert.equal(nodes(details,node=>node===retries[0]).length,0);
 retries[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls.map(call=>call.name),['rewrite.retry','state.snapshot']);
 assert.equal(calls[0].payload.sessionId,'synthetic-result');assert.equal(calls[0].payload.expectedGeneration,1);
 assert.deepEqual(opened,[]);
});
await test('Main window preserves recording controls and recoverable recognition failures',()=>{
 for(const state of ['starting','recording','finalizingAsr','rewriting','failed','incomplete']){
  const {tree,calls,opened}=renderRecovery({...session(state),error:state==='failed'?'合成识别失败':undefined,canCopyRecovery:true});
  assert(tree,`${state} should remain actionable`);assert.deepEqual(calls,[]);assert.deepEqual(opened,[]);
  if(['failed','incomplete'].includes(state))assert.equal(nodes(tree,node=>node.type==='button'&&node.props.children==='复制已有文字').length,1);
 }
});
await test('A real saved-result error remains visible even when the dispatch receipt is unconfirmed',()=>{
 const message='本机输入回执未保存；不会再次自动输入，请核对目标后手动复制';
 const {tree,calls}=renderRecovery({...session('ready','unconfirmed','inputDispatchedUnconfirmed'),error:message});
 assert(tree);assert.equal(nodes(tree,node=>node.type==='p'&&node.props.children===message).length,1);assert.deepEqual(calls,[]);
});
await test('Compact state mapping requires actual capture and never reports unconfirmed paste as success',()=>{
 assert.equal(recorderPresentation({...session('recording'),captureReady:false}).label,'准备录音');
 assert.equal(recorderPresentation({...session('recording'),captureReady:true}).label,'正在聆听');
 assert.equal(recorderPresentation(session('finalizingAsr')).label,'正在完成识别');
 assert.equal(recorderPresentation(session('rewriting')).label,'正在整理');
 const normal=recorderPresentation(session('ready','unconfirmed'));
 assert.equal(normal.state,'settled');assert.equal(normal.primary,null);assert.equal(normal.showResult,false);assert.notEqual(normal.label,'已填入');
});
await test('Live microphone feedback does not wait for the provider connection',()=>{
 for(const state of ['starting','recording']){
  for(const providerReady of [false,true]){
   const live={...session(state),captureReady:true,providerReady,level:0.2};
   const view=recorderPresentation(live);
   assert.equal(view.label,'正在聆听');assert.equal(view.waveform,true);
   assert.equal(view.canStop,true);assert.equal(view.close,'cancel');
   setDesktop({available:true,error:'',session:live,command:async()=>{}});
   assert.equal(nodes(RecorderWindow(),node=>node.type==='waveform').length,1);
  }
 }
});
await test('Provider readiness alone cannot start the microphone feedback, and stopping retires it',()=>{
 for(const captureReady of [false,undefined]){
  const view=recorderPresentation({...session('starting'),captureReady,providerReady:true});
  assert.equal(view.label,'准备录音');assert.equal(view.waveform,false);
 }
 for(const state of ['finalizingAsr','rewriting','cancelled','failed','incomplete']){
  assert.equal(recorderPresentation({...session(state),captureReady:true,providerReady:false}).waveform,false);
 }
});
await test('Captions default off and onboarding can explicitly demonstrate them',()=>{
 const live={...session('recording'),captureReady:true};
 assert.equal(recorderPresentation(live).showCaptions,false);
 assert.equal(recorderPresentation(live,true).showCaptions,true);
 assert.equal(recorderPresentation({...live,onboardingLesson:'chat'}).showCaptions,true);
 assert.equal(recorderPresentation({...live,state:'ready'},true).showCaptions,false);
});
await test('Dismiss is separate from cancel and pending delivery cannot be dismissed',()=>{
 assert.equal(recorderPresentation(session('recording')).close,'cancel');
 for(const phase of ['failed','incomplete','cancelled'])assert.equal(recorderPresentation(session(phase)).close,'dismiss');
 for(const delivery of ['prepared','dispatched'])assert.equal(recorderPresentation(session('ready',delivery)).close,null);
 assert.equal(recorderPresentation({...session('ready','skipped'),workerReleased:false}).close,null);
});
await test('Dismiss and current result actions carry identity and never retry input',async()=>{
 const calls=[];setDesktop({available:true,error:'',session:session('ready','skipped'),command:async(name,payload)=>calls.push({name,payload})});
 let tree=RecorderWindow();
 nodes(tree,node=>node.props?.['aria-label']==='收起提示')[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls,[{name:'window.dismissRecorder',payload:{sessionId:'synthetic-result',expectedGeneration:1}}]);
 calls.length=0;tree=RecorderWindow();
 nodes(tree,node=>node.type==='button'&&node.props.children==='查看结果')[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls,[{name:'app.showMain',payload:{sessionId:'synthetic-result',expectedGeneration:1,currentResult:true}}]);
});
await test('Failed and incomplete dictations offer a single scoped recovery link, with or without text',async()=>{
 for(const state of ['failed','incomplete'])for(const canCopyRecovery of [true,false]){
  const calls=[];
  setDesktop({available:true,error:'',session:{...session(state),canCopyRecovery},command:async(name,payload)=>calls.push({name,payload})});
  const tree=RecorderWindow();
  const links=nodes(tree,node=>node.type==='button'&&node.props.children==='查看恢复');
  assert.equal(links.length,1);
  assert.equal(nodes(tree,node=>node.type==='button'&&node.props.children==='查看结果').length,0);
  assert.equal(copyButtons(tree).length,Number(canCopyRecovery));
  links[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls,[{name:'app.showMain',payload:{sessionId:'synthetic-result',expectedGeneration:1,currentResult:true}}]);
 }
});
await test('Partial input and receipt persistence errors retain a copy action, without automatic re-paste',()=>{
 for(const extra of [{deliveryFailureReason:'partialInputUnconfirmed'},{error:'输入回执未保存'}]){
  const view=recorderPresentation({...session('ready','unconfirmed'),...extra});assert.equal(view.state,'attention');assert.equal(view.primary,'copyOutput');assert.equal(view.close,'dismiss');
 }
});
await test('Recovered results expose one working result action in the actual recorder component',async()=>{
 for(const kind of ['reviewedDraft','basicCleanup']){
  const calls=[];
  setDesktop({available:true,error:'',session:{...session('ready','unconfirmed'),rewriteRecovery:{kind,cause:'timeout'}},command:async(name,payload)=>calls.push({name,payload})});
  const buttons=nodes(RecorderWindow(),node=>node.type==='button'&&node.props.children==='查看结果');
  assert.equal(buttons.length,1);
  buttons[0].props.onClick();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls,[{name:'app.showMain',payload:{sessionId:'synthetic-result',expectedGeneration:1,currentResult:true}}]);
 }
});
const receipt={status:tests.every(test=>test.status==='PASS')?'PASS':'FAIL',scope:'Presentation logic and actual recorder/main-window recovery render and handlers with synthetic hooks and command spies. No DOM, native acceptance, automatic paste, microphone, provider, or user data.',sourceSha256:createHash('sha256').update(source).digest('hex'),recorderSourceSha256:createHash('sha256').update(recorderSource).digest('hex'),modesSourceSha256:createHash('sha256').update(modesSource).digest('hex'),sessionRecoverySourceSha256:createHash('sha256').update(recoverySource).digest('hex'),tests};
await writeFile(out+'/helper-receipt.json',JSON.stringify(receipt,null,2)+'\n');console.log(JSON.stringify(receipt,null,2));process.exitCode=receipt.status==='PASS'?0:1;
