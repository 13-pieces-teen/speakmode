import { primaryModifier } from '../platform';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Button, TextArea } from '@radix-ui/themes';
import { LucianCopyMark } from './LucianCopyMark';
import { serializeRecord, type Dictation } from '../model';
import { useDesktop } from '../services/DesktopProvider';

/** Feedback and clipboard recovery occupy document space, never cover content. */
export function CopyAction({ record, label = '复制', children, sourceOnly = !record.revision, allowSummary = false }: {
  record: Dictation; label?: string; children?: ReactNode; sourceOnly?: boolean; allowSummary?: boolean;
}) {
  const desktop = useDesktop();
  const [copied, setCopied] = useState(false);
  const [copying, setCopying] = useState(false);
  const [instantFeedback, setInstantFeedback] = useState(true);
  const [manual, setManual] = useState('');
  const [error, setError] = useState(false);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const textRef = useRef<HTMLTextAreaElement>(null);
  const generation = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const explanationId = useId();
  useEffect(() => {
    generation.current += 1;
    setCopying(false);
    setCopied(false);
    setManual('');
    setError(false);
    return () => { generation.current += 1; clearTimeout(timer.current); };
  }, [record.id, record.revision, record.sourceRevisionId, sourceOnly]);
  useEffect(() => {
    if (!manual) return;
    textRef.current?.focus({ preventScroll: true });
    textRef.current?.select();
    textRef.current?.scrollIntoView({ block: 'nearest', behavior: 'instant' });
  }, [manual]);
  async function copy(immediate: boolean) {
    if (copying) return;
    const current = generation.current;
    clearTimeout(timer.current);
    setCopying(true);
    setCopied(false);
    setError(false);
    try {
      // Native copy resolves the entire revision. Never copy the 160-character excerpt.
      await desktop.command('result.copy', { resultId: record.id, sessionId: record.id, outputRevisionId: record.revision || null, sourceRevisionId: record.sourceRevisionId, sourceOnly });
      if (current !== generation.current) return;
      setInstantFeedback(immediate);
      setManual('');
      setCopied(true);
      timer.current = setTimeout(() => setCopied(false), 3000);
    } catch (failure) {
      if (current !== generation.current) return;
      setInstantFeedback(immediate);
      setCopied(false);
      if (failure && typeof failure === 'object' && 'code' in failure && failure.code === 'revisionConflict') {
        setError(true);
        return;
      }
      const full = record.previewOnly ? await desktop.loadRecord(record.id).catch(() => null) : record;
      if (current !== generation.current) return;
      if (!full?.detail || full.revision !== record.revision || full.sourceRevisionId !== record.sourceRevisionId) {
        setError(true);
        return;
      }
      setManual(sourceOnly ? full.source.join('\n\n') : serializeRecord(full));
    } finally {
      if (current === generation.current) setCopying(false);
    }
  }
  function closeManual() {
    setManual('');
    buttonRef.current?.focus({ preventScroll: true });
    buttonRef.current?.scrollIntoView({ block: 'nearest', behavior: 'instant' });
  }
  return <div className="copy-action">
    <div className="copy-actions-row">
      <Button ref={buttonRef} onClick={event => void copy(event.detail === 0)} disabled={!desktop.available || (record.previewOnly && !allowSummary)}
        aria-disabled={copying || undefined} aria-busy={copying} className="copy-primary" aria-label={label}>
        <LucianCopyMark copied={copied} instant={instantFeedback} /><span>{copying ? '复制中…' : copied ? '已复制' : label}</span>
      </Button>
      {children}
      <span className="sr-only" role="status" aria-live="polite">{copied ? (sourceOnly ? '已复制识别稿。' : '已复制当前结果。') : ''}</span>
    </div>
    {error && <p role="alert" className="inline-error">无法读取此版本，请重新打开记录后复制。</p>}
    {manual && <section className="copy-recovery" aria-label="手动复制结果" onKeyDown={event => {
      if (event.key === 'Escape') { event.stopPropagation(); closeManual(); }
    }}>
      <p id={explanationId}>自动复制未完成。文字已选中，按 {primaryModifier} + C 手动复制。</p>
      <TextArea ref={textRef} aria-label="需要复制的结果" aria-describedby={explanationId} value={manual} readOnly rows={6} />
      <div className="copy-recovery-actions"><Button variant="soft" color="gray" onClick={closeManual}>收起</Button></div>
    </section>}
  </div>;
}


