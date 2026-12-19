// Exercise the production hook with synthetic IPC only. No desktop, microphone or cloud.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import ts from '../app/node_modules/typescript/lib/typescript.js';

const source = await readFile(new URL('../app/src/onboarding/usePractice.ts', import.meta.url), 'utf8');
const compiled = ts.transpileModule(source, {compilerOptions: {
  target:ts.ScriptTarget.ES2022, module:ts.ModuleKind.CommonJS,
}}).outputText;
const tick = () => new Promise(resolve => setImmediate(resolve));
const failed = {sessionId:'practice',generation:1,onboardingLesson:'chat',state:'failed',workerReleased:true};
const ready = {...failed,state:'ready',sourceRevisionId:'source'};
function receipt(extra = {}, live = ready) {
  const {sessionId:id,generation,sourceRevisionId}=live;
  const modeSnapshot={modeId:live.onboardingLesson==='document'?'checklist':'auto'};
  const output={id:'initial',modeSnapshot,sessionId:id,sourceRevisionId,kind:'initial',blocks:[{text:'example'}],...extra};
  return {
    session:{id,generation,modeSnapshot,status:'ready',currentSourceId:sourceRevisionId,currentOutputId:output.id},
    source:{id:sourceRevisionId,generation,sessionId:id,complete:true,items:[{text:'source'}]},
    output,
  };
}
function harness(session, respond = () => null) {
  const calls=[], slots=[];
  let cursor=0, effects=[], changed=false;
  const desktop={
    session,
    command:async(name,payload)=>{calls.push({name,...payload});return respond(name,payload);},
    refresh:async()=>{calls.push({name:'refresh'});},
  };
  const react={
    useCallback:fn=>fn,
    useRef:initial=>slots[cursor++]??={current:initial},
    useState(initial){
      const index=cursor++;
      if (!(index in slots)) slots[index]=initial;
      return [slots[index],value=>{
        const next=typeof value==='function'?value(slots[index]):value;
        if (slots[index]!==next) { slots[index]=next;changed=true; }
      }];
    },
    useEffect(fn,deps){
      const index=cursor++, old=slots[index];
      if(!old||deps.some((value,i)=>old.deps[i]!==value)){
        effects.push(()=>{old?.cleanup?.();slots[index]={deps,cleanup:fn()};});
      }
    },
  };
  const exports={};
  const modules={react,'../services/DesktopProvider':{useDesktop:()=>desktop},
    '../services/bridge':{errorMessage:e=>e.message}};
  new Function('exports','require',compiled)(exports,name=>{
    assert.ok(Object.hasOwn(modules,name),'Unexpected dependency '+name);
    return modules[name];
  });
  const render=(lesson=desktop.session?.onboardingLesson ?? 'chat')=>{
    for(let i=0;i<6;i++){
      cursor=0;effects=[];changed=false;
      const view=exports.usePractice(lesson);
      for(const run of effects)run();
      if(!changed)return view;
    }
    throw Error('Practice did not settle');
  };
  return {calls,desktop,render,unmount:()=>slots.forEach(slot=>slot?.cleanup?.())};
}

test('Recovery commands bind only the active lesson, generation and authorized source, attempt or commit',async()=>{
  for(const [name,state,fields] of [
    ['asr.retry',{canRetryAsr:true,asrAttemptId:'attempt'},{failedAttemptId:'attempt'}],
    ['result.retrySave',{canRetrySave:true,pendingCommitId:'save'},{pendingCommitId:'save'}],
    ['rewrite.retry',{canRetryRewrite:true,sourceRevisionId:'source'},{sourceRevisionId:'source'}],
    ['result.useSource',{canUseSource:true,sourceRevisionId:'source'},{resultId:'practice',sourceRevisionId:'source'}],
  ]) {
    const f=harness({...failed,...state});
    await f.render('document').perform(name);
    assert.equal(f.calls.length,0);
    await f.render().perform(name);
    assert.deepEqual(f.calls,[{name,sessionId:'practice',expectedGeneration:1,...fields},{name:'refresh'}]);
  }
});

test('A stale save click cannot target a newer pending commit, and a failed retry still refreshes state',async()=>{
  const f=harness({...failed,canRetrySave:true,pendingCommitId:'old'},()=>{throw Error('storage full');});
  const old=f.render();
  f.desktop.session={...failed,canRetrySave:true};
  assert.equal(f.render().canRetrySave,false);
  await old.perform('result.retrySave');
  assert.equal(f.calls.length,0);
  f.desktop.session={...failed,canRetrySave:true,pendingCommitId:'new'};
  await f.render().perform('result.retrySave');
  assert.equal(f.calls[0].pendingCommitId,'new');
  assert.equal(f.calls[1].name,'refresh');
  assert.equal(f.render().error,'storage full');
});

test('A resolved failed retry is actionable, and releasing a worker is required before reading Ready',async()=>{
  const f=harness({...failed,canRetryRewrite:true,sourceRevisionId:'source'},name=>
    name==='history.get'?receipt():{...failed,error:'not accepted'});
  await f.render().perform('rewrite.retry');
  assert.equal(f.render().error,'not accepted');
  f.desktop.session={...ready,workerReleased:false};
  assert.ok(f.render().busy);
  assert.equal(f.render().canCancel,false);
  assert.equal(f.calls.some(call=>call.name==='history.get'),false);
  f.desktop.session=ready;
  assert.ok(f.render().loading);
  await tick();
  assert.ok(f.render().ready);
});

test('A retry in progress can be cancelled once, and the retired response cannot revive it',async()=>{
  const delayed=Promise.withResolvers();
  const f=harness({...failed,canRetryRewrite:true,sourceRevisionId:'source'},name=>name==='rewrite.retry'?delayed.promise:null);
  const retry=f.render().perform('rewrite.retry');
  f.desktop.session={...ready,state:'rewriting',workerReleased:false};
  const live=f.render();
  assert.ok(live.pending&&live.canCancel);
  await Promise.all([live.perform('session.cancel'),live.perform('session.cancel')]);
  f.desktop.session={...ready,state:'cancelled',sourceRevisionId:null};
  f.render();
  delayed.reject(Error('old response'));await retry;
  assert.equal(f.calls.filter(call=>call.name==='session.cancel').length,1);
  assert.equal(f.render().error,'');assert.equal(f.render().detail,null);
});

test('A late read, wrong source or transient failure cannot supply practice completion',async()=>{
  const delayed=Promise.withResolvers();
  const next={...ready,sourceRevisionId:'next'};
  const responses=[()=>delayed.promise,()=>receipt(),()=>{throw Error('read failed');},()=>receipt({},next)];
  const f=harness(ready,()=>responses.shift()());
  f.render();
  f.desktop.session=next;f.render();
  delayed.resolve(receipt());await tick();
  assert.ok(f.render().canReload&&!f.render().ready);
  f.render().reload();f.render();await tick();
  assert.equal(f.render().error,'read failed');
  f.render().reload();f.render();await tick();
  assert.equal(f.render().detail.source.id,'next');assert.equal(f.render().error,'');
});

function candidate(payload,extra={}) {
  return {...payload,id:payload.runId,kind:'adopt',modeSnapshot:{modeId:payload.modeId},blocks:[{text:'reviewed'}],...extra};
}
test('Ready retries use the lesson instruction for fallback, recovery and explicitly adopted source',async()=>{
  for(const [lesson,modeId,output] of [
    ['chat','auto',{rewriteFallback:'timeout'}],
    ['document','checklist',{rewriteRecovery:{kind:'automaticRewrite'}}],
    ['document','checklist',{kind:'useSource'}],
  ]){
    let draft;
    const live={...ready,onboardingLesson:lesson};
    const f=harness(live,(name,payload)=>{
      if(name==='history.get')return receipt(output,live);
      if(name==='history.rewrite')return draft=candidate(payload);
      if(name==='revision.adopt')return receipt({...draft,id:'saved'},live);
      throw Error('Unexpected '+name);
    });
    f.render();await tick();
    const retry=f.render().retryRewrite;
    await Promise.all([retry(),retry()]);
    assert.equal(f.render().detail.output.id,'saved');
    assert.equal(f.calls[1].modeId,modeId);
    assert.equal(f.calls[2].candidateId,f.calls[1].runId);
    assert.deepEqual(f.calls.map(c=>c.name),['history.get','history.rewrite','revision.adopt','refresh']);
  }
});

test('A rewrite under a different command while paused cannot complete a practice',async()=>{
  const f=harness(ready,()=>receipt({modeSnapshot:{modeId:'email'}}));
  f.render();await tick();
  assert.equal(f.render().ready,false);
  assert.match(f.render().error,/指令已经变化/);
});

test('A rejected or stale candidate is never adopted and leaves the original result available',async()=>{
  for(const flags of [{reviewIssues:['reviewRejected']},{sourceRevisionId:'other'},{id:'wrong'}]){
    const f=harness(ready,(name,payload)=>name==='history.get'?receipt({rewriteFallback:'timeout'}):candidate(payload,flags));
    f.render();await tick();await f.render().retryRewrite();
    assert.ok(f.render().error);assert.equal(f.render().detail.output.id,'initial');
    assert.deepEqual(f.calls.map(c=>c.name),['history.get','history.rewrite','history.cancelCandidate']);
    assert.equal(f.calls[2].runId,f.calls[1].runId);
  }
});

test('Cancelling or retiring a practice cancels only its own pending rewrite',async()=>{
  for(const action of ['cancel','replace','unmount']){
    const delayed=Promise.withResolvers();
    const f=harness(ready,name=>name==='history.get'?receipt({rewriteFallback:'timeout'}):name==='history.rewrite'?delayed.promise:null);
    f.render();await tick();
    const retry=f.render().retryRewrite();
    assert.ok(f.render().canCancelRewrite);
    if(action==='cancel')await f.render().cancelRewrite();
    if(action==='replace'){f.desktop.session={...failed,generation:2};f.render();}
    if(action==='unmount')f.unmount();
    delayed.resolve(candidate(f.calls[1]));await retry;
    assert.deepEqual(f.calls.map(c=>c.name),['history.get','history.rewrite','history.cancelCandidate']);
    assert.equal(f.calls[2].runId,f.calls[1].runId);
  }
});
