import {useCallback, useEffect, useRef, useState} from 'react';
import {useDesktop} from '../services/DesktopProvider';
import {errorMessage} from '../services/bridge';
import type {HistoryCandidate, HistoryDetail, LiveSession} from '../services/contracts';
import type {OnboardingLesson} from './types';

type Result = HistoryDetail & {output: NonNullable<HistoryDetail['output']>};
type ReadResult = {key:string; detail:Result|null; error:string};
type Operation = {name:string; cancel?:()=>Promise<void>};

function checkedResult(value:HistoryDetail, id:string, generation:number, sourceId:string, modeId:string):Result {
  const {session, source, output} = value;
  if (session.id !== id || session.generation !== generation || session.status !== 'ready'
      || source.sessionId !== id || source.generation !== generation || !source.complete
      || session.currentSourceId !== sourceId || source.id !== sourceId || !source.items.some(item => item.text.trim())
      || !output?.id || session.currentOutputId !== output.id || output.sessionId !== id
      || output.sourceRevisionId !== sourceId || !output.blocks.some(block => block.text.trim())) {
    throw new Error('这次练习的识别稿或成稿已变化，请重新读取结果。');
  }
  if (session.modeSnapshot.modeId !== modeId || output.modeSnapshot.modeId !== modeId) {
    throw new Error('练习使用的指令已经变化，请重新口述。');
  }
  return {...value, output};
}

export function usePractice(lesson:OnboardingLesson|null) {
  const {session:live, command, refresh} = useDesktop();
  const session = lesson && live?.onboardingLesson === lesson ? live : null;
  const id = session?.sessionId ?? session?.id;
  const generation = session?.generation;
  const sourceId = session?.sourceRevisionId;
  const modeId = lesson === 'document' ? 'checklist' : 'auto';
  const phase = session?.state.toLowerCase();
  const released = session?.workerReleased === true && !session.cancelPending;
  const cleanupFailed = session?.errorCode === 'cancel_cleanup_failed';
  const recording = !session?.cancelPending && (phase === 'starting' || phase === 'recording');
  const running = recording || phase === 'finalizingasr' || phase === 'rewriting';
  const busy = !!session && (!released || running || cleanupFailed);
  const recoverable = !!id && generation !== undefined && !busy && (phase === 'failed' || phase === 'incomplete');
  const canRetrySave = recoverable && !!session?.canRetrySave && !!session.pendingCommitId;
  const canRetryAsr = recoverable && !!session?.canRetryAsr && !!session.asrAttemptId;
  const canRetryRewrite = recoverable && !!session?.canRetryRewrite && !!sourceId;
  const canUseSource = recoverable && !!session?.canUseSource && !!sourceId;

  const [loaded, setLoaded] = useState<ReadResult|null>(null);
  const [failure, setFailure] = useState<{owner:string; message:string}|null>(null);
  const [action, setAction] = useState('');
  const [read, setRead] = useState(0);
  const active = useRef<Operation|null>(null);
  const owner = JSON.stringify([lesson, id, generation, sourceId]);
  const ownerRef = useRef(owner); ownerRef.current = owner;
  const commandKey = JSON.stringify([owner, phase, released, session?.asrAttemptId, session?.pendingCommitId]);
  const commandRef = useRef(commandKey); commandRef.current = commandKey;
  const key = phase === 'ready' && !busy ? owner + ':' + read : null;
  const keyRef = useRef(key); keyRef.current = key;
  const receipt = key && loaded?.key === key ? loaded : null;
  const detail = receipt?.detail ?? null;
  const loading = !!key && !receipt;
  const canReload = !!receipt?.error;
  const ready = !!detail;
  const error = (failure?.owner === owner && failure.message) || receipt?.error ||
    (recoverable && !session?.error ? session?.message || '练习未完成，请重试或重新录音。' : '');
  const cancelling = !!session?.cancelPending || action === 'session.cancel';
  const canCancel = !!id && generation !== undefined && !cancelling && (running || cleanupFailed);
  const rewriting = action === 'history.rewrite' || action === 'revision.adopt';
  const pending = !!action || loading || cancelling;

  // Superseding a practice never lets a late command unlock the new one.
  // Only the matching candidate may be cancelled, never another recording.
  useEffect(() => {
    ownerRef.current = owner;
    setAction(''); setFailure(null);
    return () => {
      if (ownerRef.current === owner) ownerRef.current = '';
      const operation = active.current;
      active.current = null;
      void operation?.cancel?.().catch(() => {});
    };
  }, [owner]);

  // A failed checkpoint can carry a source ID without any saved result.
  // Read only after Ready and resource release, including memory-only results.
  useEffect(() => {
    if (!key) { setLoaded(null); return; }
    let current = true;
    async function load(key:string) {
      try {
        if (!id || generation === undefined || !sourceId) throw new Error('练习结果暂不可用，请重新读取。');
        const value = await command<HistoryDetail>('history.get', {sessionId:id});
        const detail = checkedResult(value, id, generation, sourceId, modeId);
        if (current && keyRef.current === key) setLoaded({key, detail, error:''});
      } catch (e) {
        if (current && keyRef.current === key) setLoaded({key, detail:null, error:errorMessage(e)});
      }
    }
    void load(key);
    return () => { current = false; };
  }, [id, generation, sourceId, modeId, command, key]);

  const reload = useCallback(() => {
    if (active.current || !canReload || keyRef.current !== key) return;
    setFailure(null);
    if (!sourceId || !id || generation === undefined) void refresh().catch(() => {});
    setRead(value => value + 1);
  }, [canReload, key, sourceId, id, generation, refresh]);

  // Rework an already saved result without repeating the initial commit,
  // recording, usage accounting or delivery to another application.
  const retryRewrite = useCallback(async () => {
    if (active.current || !key || keyRef.current !== key || !detail || !lesson || !id || generation === undefined) return;
    const original = detail.output;
    if (!original.rewriteFallback && !original.rewriteRecovery && original.kind !== 'useSource') return;
    const runId = crypto.randomUUID();
    const operation:Operation = {name:'history.rewrite',
      cancel:() => command('history.cancelCandidate', {sessionId:id,runId})};
    const current = () => active.current === operation && keyRef.current === key;
    active.current = operation;
    setAction(operation.name); setFailure(null);
    let adopted = false;
    try {
      const candidate = await command<HistoryCandidate>('history.rewrite', {
        sessionId:id, sourceRevisionId:detail.source.id, baseRevisionId:original.id, modeId, runId,
      });
      if (!current()) return;
      if (candidate.id !== runId || candidate.sessionId !== id || candidate.sourceRevisionId !== detail.source.id
          || candidate.baseRevisionId !== original.id || candidate.modeSnapshot.modeId !== modeId) {
        throw new Error('练习或候选版本已变化，未替换当前结果。');
      }
      if (candidate.reviewIssues?.length || candidate.rewriteFallback || candidate.rewriteRecovery
          || !candidate.blocks.some(block => block.text.trim())) {
        throw new Error('这次整理未通过完整检查。已保留上次结果，可重试或核对后继续。');
      }
      operation.cancel = undefined;
      setAction('revision.adopt');
      const value = await command<HistoryDetail>('revision.adopt', {
        sessionId:id, expectedCurrentRevisionId:original.id, candidateId:runId,
      });
      adopted = true;
      if (!current()) return;
      const saved = checkedResult(value, id, generation, detail.source.id, modeId);
      if (saved.output.baseRevisionId !== original.id || saved.output.modeSnapshot.modeId !== modeId
          || saved.output.id === original.id || saved.output.kind !== 'adopt') {
        throw new Error('练习结果版本已变化，请重新读取。');
      }
      setLoaded({key, detail:saved, error:''});
      // A later device/list refresh failure cannot invalidate the saved receipt.
      await refresh().catch(e => { if (current()) setFailure({owner,message:errorMessage(e)}); });
    } catch (e) {
      if (!current()) return;
      if (adopted) setLoaded({key, detail:null, error:errorMessage(e)});
      else setFailure({owner,message:errorMessage(e)});
    } finally {
      if (active.current === operation) {
        if (!adopted) void command('history.cancelCandidate',{sessionId:id,runId}).catch(() => {});
        active.current = null; setAction('');
      }
    }
  }, [command, refresh, detail, lesson, id, generation, modeId, owner, key]);

  const cancelRewrite = useCallback(async () => {
    const operation = active.current;
    if (!operation?.cancel || ownerRef.current !== owner) return;
    const cancelling:Operation = {name:'history.cancelCandidate'};
    active.current = cancelling; setAction(cancelling.name);
    try { await operation.cancel(); }
    catch (e) { if (active.current === cancelling) setFailure({owner,message:errorMessage(e)}); }
    finally { if (active.current === cancelling) { active.current = null; setAction(''); } }
  }, [owner]);

  const perform = useCallback(async (name:string, extra:Record<string,unknown> = {}) => {
    if (!lesson || ownerRef.current !== owner || commandRef.current !== commandKey ||
        loading || (active.current && name !== 'session.cancel')) return;
    const allowed:Record<string,boolean> = {
      'session.start':!busy, 'session.stop':recording, 'session.cancel':canCancel,
      'asr.retry':canRetryAsr, 'rewrite.retry':canRetryRewrite,
      'result.retrySave':canRetrySave, 'result.useSource':canUseSource,
    };
    if (!allowed[name] || (name === 'session.cancel' && active.current?.name === name)) return;
    const payload = name === 'session.start' ? extra : {
      ...extra, sessionId:id, expectedGeneration:generation,
      ...(name === 'asr.retry' ? {failedAttemptId:session?.asrAttemptId} : {}),
      ...(name === 'result.retrySave' ? {pendingCommitId:session?.pendingCommitId} : {}),
      ...(name === 'result.useSource' ? {resultId:id} : {}),
      ...(sourceId ? {sourceRevisionId:sourceId} : {}),
    };
    const operation:Operation = {name};
    active.current = operation;
    setAction(name); setFailure(null);
    try {
      const result = await command<LiveSession|HistoryDetail|null>(name,payload);
      // Native retries can resolve successfully with a failed session view.
      if (result && 'state' in result && ['failed','incomplete'].includes(result.state.toLowerCase())
          && active.current === operation && (result.sessionId ?? result.id) === id
          && result.generation === (name === 'asr.retry' ? Number(generation) + 1 : generation)) {
        setFailure({owner,message:result.error || result.message || '练习处理未完成，请重试。'});
      }
    } catch (e) {
      if (active.current === operation && ownerRef.current === owner) setFailure({owner,message:errorMessage(e)});
    } finally {
      // A save retry can commit the source and then fail model preflight.
      // Refresh even after rejection so the next action uses the new IDs.
      if (active.current === operation) {
        try { await refresh(); }
        catch (e) { if (active.current === operation) setFailure(previous => previous ?? {owner,message:errorMessage(e)}); }
        if (active.current === operation) { active.current = null; setAction(''); }
      }
    }
  }, [lesson, owner, commandKey, loading, busy, recording, canCancel, canRetryAsr, canRetrySave, canRetryRewrite,
      canUseSource, id, generation, sourceId, session?.asrAttemptId, session?.pendingCommitId, command, refresh]);

  return {session, id, generation, recording, busy, detail, error, pending, rewriting, retryRewrite, perform, reload,
    ready, loading, canReload, canCancel, cancelling, canRetrySave, canRetryAsr, canRetryRewrite, canUseSource,
    canCancelRewrite:action === 'history.rewrite', cancelRewrite};
}
