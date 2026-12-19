import { Fragment, useEffect, useMemo, useRef, useState } from 'react';
import { Button, Select, TextArea } from '@radix-ui/themes';
import { ArrowRightIcon, CheckIcon } from '@radix-ui/react-icons';
import { PersonalizationReference } from '../components/PersonalizationReference';
import { candidateDiff } from '../components/candidateDiff';
import { useDesktop } from '../services/DesktopProvider';
import { errorMessage } from '../services/bridge';
import type { HistoryPage } from '../services/contracts';
import {
  hasPersonalizationForScene,
  personalizationForScene,
  sceneNames,
  scenes,
  trialTextError,
  type PersonalizationComparison,
  type PersonalizationConfig,
  type PersonalizationVerdict,
} from '../services/personalization';
import { clearDeletedPersonalizationReferences } from '../services/personalizationReferences';
import { commandName, fromModeId } from '../model';
import type { AppWritingScene } from '../appWriting';

type Props = {
  modeId: string;
  setModeId: (id: string) => void;
  config: PersonalizationConfig;
  supported: boolean;
  untested: boolean;
  dirty: boolean;
  saving: boolean;
  canSave: boolean;
  save: () => Promise<void>;
  comparing: boolean;
  setComparing: (value: boolean) => void;
  onProvider: () => void;
  onStats: () => void;
  onNotice: (message: string) => void;
  onEnable: () => void;
  onStyle: () => void;
};

const sample =
  '今天同步三件事。登录页已经完成。支付页还在联调，预计周五完成。发布前先补一轮回归测试，通过以后再上线。';
function sceneFor(modeId: string): AppWritingScene {
  return scenes.includes(modeId as AppWritingScene) ? (modeId as AppWritingScene) : 'general';
}

export function PersonalizationTrial({
  modeId,
  setModeId,
  config,
  supported,
  untested,
  dirty,
  saving,
  canSave,
  save,
  comparing,
  setComparing,
  onProvider,
  onStats,
  onNotice,
  onEnable,
  onStyle,
}: Props) {
  const desktop = useDesktop();
  const [source, setSource] = useState<'sample' | 'paste' | 'history'>('sample');
  const [pasted, setPasted] = useState(''),
    [example, setExample] = useState(sample);
  const [history, setHistory] = useState<HistoryPage | null>(null),
    [historyError, setHistoryError] = useState(''),
    [refresh, setRefresh] = useState(0);
  const [historyId, setHistoryId] = useState('');
  const [comparison, setComparison] = useState<PersonalizationComparison | null>(null),
    [error, setError] = useState('');
  const [cancelPending, setCancelPending] = useState(false),
    [feedback, setFeedback] = useState<PersonalizationVerdict | null>(null),
    [feedbackBusy, setFeedbackBusy] = useState(false);
  const active = useRef(true),
    operation = useRef<string | null>(null),
    cancelRequested = useRef(false),
    rating = useRef(0),
    launching = useRef(false);
  const pendingResult = useRef<HTMLDivElement>(null);
  const enabled = useRef(config.enabled);
  enabled.current = config.enabled;
  const text = source === 'paste' ? pasted : example;
  const mode = desktop.modes.find((item) => item.id === modeId);
  const trialScene = sceneFor(modeId);
  const { profile, hasStyle, overridden } = personalizationForScene(config, trialScene);
  const available = hasStyle || !!profile;
  const alternative = desktop.modes.find((item) => hasPersonalizationForScene(config, sceneFor(item.id)));
  const configured = desktop.provider.rewriteCredentialConfigured ?? desktop.provider.configured;
  const selectedHistory = history?.items.find((record) => record.sessionId === historyId);
  const reset = () => {
    rating.current++;
    setComparison(null);
    setFeedback(null);
    setFeedbackBusy(false);
    setError('');
  };
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      rating.current++;
      const id = operation.current;
      if (id) void desktop.command('personalization.cancel', { operationId: id }).catch(() => {});
    };
  }, [desktop.command]);
  useEffect(() => {
    if (source !== 'history') return;
    let current = true;
    setHistory(null);
    setHistoryError('');
    // Use the most recent records independently of any search on the history page.
    void desktop
      .command<HistoryPage>('history.list', { query: '', cursor: null, limit: 20 })
      .then((result) => {
        if (current) setHistory(result);
      })
      .catch((reason) => {
        if (current) setHistoryError(errorMessage(reason));
      });
    return () => {
      current = false;
    };
  }, [source, refresh, desktop.command]);
  useEffect(() => {
    setComparison((previous) => clearDeletedPersonalizationReferences(previous, desktop.personalizationReferences));
  }, [desktop.personalizationReferences]);
  useEffect(() => {
    reset();
  }, [config, modeId]);
  useEffect(() => {
    if (comparison) pendingResult.current?.scrollIntoView({ block: 'nearest' });
  }, [comparison?.comparisonId]);
  const hint = !configured
    ? '需要先配置文字整理服务。'
    : !supported
      ? '所选文字服务暂不支持个性化。'
      : !config.enabled
        ? '个性化已关闭。'
        : !mode
          ? '请选择一条可用的指令。'
          : !available
            ? sceneNames[trialScene] + '场合还没有可参考的背景或习惯。'
            : !canSave
              ? '请先处理设置中的提示。'
              : source === 'history'
                ? historyError ||
                  (!history
                    ? '正在读取历史记录…'
                    : !selectedHistory
                      ? history.items.length
                        ? '请选择一条历史记录。'
                        : '暂无历史记录，可以使用示例或粘贴文字。'
                      : '')
                : trialTextError(text);
  async function compare() {
    if (hint || comparing || saving || operation.current || launching.current) return;
    launching.current = true;
    try {
      if (dirty) await save();
    } catch {
      return;
    } finally {
      launching.current = false;
    }
    if (!active.current || !enabled.current) return;
    const id = crypto.randomUUID();
    operation.current = id;
    cancelRequested.current = false;
    setComparing(true);
    reset();
    onNotice('');
    try {
      let input: Record<string, unknown> = { kind: 'text', text };
      if (source === 'history') {
        const record = await desktop.loadRecord(historyId);
        if (!record.detail?.source.complete) throw new Error('这条记录的识别原文不完整，请选择其他记录。');
        input = { kind: 'history', sessionId: historyId, sourceRevisionId: record.detail.source.id };
      }
      if (!active.current || !enabled.current || cancelRequested.current) return;
      const result = await desktop.command<PersonalizationComparison>('personalization.compare', {
        operationId: id,
        source: input,
        modeId,
      });
      if (!active.current || operation.current !== id || !enabled.current) return;
      if (cancelRequested.current) {
        onNotice('对照已取消，原文已保留。');
        return;
      }
      setComparison(result);
      if (!result.valid) setError('这次未形成有效对照。失败、取消或回退到原文的结果不能评价。');
    } catch (reason) {
      if (active.current && operation.current === id && enabled.current) {
        if (cancelRequested.current) onNotice('对照已取消，原文已保留。');
        else setError(errorMessage(reason));
      }
    } finally {
      if (operation.current === id) {
        operation.current = null;
        if (active.current) {
          setComparing(false);
          setCancelPending(false);
          onStats();
        }
      }
    }
  }
  async function cancel() {
    const id = operation.current;
    if (!id || cancelPending) return;
    cancelRequested.current = true;
    setCancelPending(true);
    try {
      await desktop.command('personalization.cancel', { operationId: id });
      if (active.current && operation.current === id) onNotice('正在取消对照…');
    } catch (reason) {
      if (active.current && operation.current === id) {
        setError(errorMessage(reason));
        cancelRequested.current = false;
        setCancelPending(false);
      }
    }
  }
  async function rate(verdict: PersonalizationVerdict) {
    if (!comparison?.valid || feedbackBusy) return;
    const ticket = ++rating.current;
    setFeedbackBusy(true);
    setError('');
    try {
      await desktop.command('personalization.feedback', { comparisonId: comparison.comparisonId, verdict });
      if (active.current) {
        if (ticket === rating.current) {
          setFeedback(verdict);
          onNotice('已保存评价，写作设置保持不变。');
        }
        onStats();
      }
    } catch (reason) {
      if (active.current && ticket === rating.current) setError(errorMessage(reason));
    } finally {
      if (active.current && ticket === rating.current) setFeedbackBusy(false);
    }
  }
  return (
    <>
      <section className="personalization-trial" aria-labelledby="personalization-trial-title">
        <header>
          <h2 id="personalization-trial-title">对比试写</h2>
          <details>
            <summary>如何试写</summary>
            <p>
              使用相同原文分别生成基础版和个性化版。只展示结果，不读取其他应用的输入内容，也不会自动填入。
              {untested ? '所选模型的个性化效果尚未实测。' : ''}
            </p>
          </details>
        </header>
        <fieldset className="personalization-fieldset" disabled={saving || comparing}>
          <div className="personalization-trial-controls">
            <Select.Root
              value={source}
              onValueChange={(value) => {
                setSource(value as typeof source);
                reset();
              }}
            >
              <Select.Trigger aria-label="试写内容来源" variant="ghost" />
              <Select.Content>
                <Select.Item value="sample">示例口述</Select.Item>
                <Select.Item value="paste">粘贴文字</Select.Item>
                <Select.Item value="history">从历史选择</Select.Item>
              </Select.Content>
            </Select.Root>
            <Select.Root
              value={mode?.id ?? ''}
              onValueChange={(value) => {
                setModeId(value);
                reset();
              }}
            >
              <Select.Trigger aria-label="试写指令" placeholder="选择指令" variant="ghost" />
              <Select.Content>
                {desktop.modes.map((item) => (
                  <Select.Item key={item.id} value={item.id}>
                    {commandName(fromModeId(item.id),item.name)}
                  </Select.Item>
                ))}
              </Select.Content>
            </Select.Root>
          </div>
          {source === 'history' ? (
            <div className="trial-history">
              <Select.Root
                value={selectedHistory?.sessionId ?? 'none'}
                onValueChange={(value) => {
                  setHistoryId(value);
                  reset();
                }}
                disabled={!history?.items.length || saving || comparing}
              >
                <Select.Trigger aria-label="用于对照的历史记录" placeholder="选择历史记录" />
                <Select.Content>
                  <Select.Item value="none" disabled>
                    选择历史记录
                  </Select.Item>
                  {history?.items.map((record) => (
                    <Select.Item key={record.sessionId} value={record.sessionId}>
                      {record.title.slice(0, 50)}
                    </Select.Item>
                  ))}
                </Select.Content>
              </Select.Root>
              <p>最近 20 条记录，使用完整的识别原文。</p>
              {historyError && (
                <Button variant="soft" onClick={() => setRefresh((value) => value + 1)}>
                  重试读取
                </Button>
              )}
            </div>
          ) : (
            <>
              <TextArea
                value={text}
                aria-label="试写口述原文"
                rows={4}
                placeholder="输入一段你平时会说的话…"
                onChange={(event) => {
                  if (source === 'paste') setPasted(event.target.value);
                  else setExample(event.target.value);
                  reset();
                }}
              />
              {source === 'sample' && example !== sample && (
                <button
                  type="button"
                  className="trial-reset"
                  onClick={() => {
                    setExample(sample);
                    reset();
                  }}
                >
                  恢复示例
                </button>
              )}
            </>
          )}
        </fieldset>
        {config.enabled && available && mode && (
          <div className="trial-applies">
            <span>
              {sceneNames[trialScene]}场合{dirty ? '保存后' : ''}参考
            </span>
            <strong>
              {[profile?.name, hasStyle ? (overridden ? '单独写法' : '通用习惯') : null].filter(Boolean).join(' · ')}
            </strong>
          </div>
        )}
        {hint && (
          <div className="trial-hint" id="trial-hint" role="status">
            <span>{hint}</span>
            {!configured || !supported ? (
              <button type="button" onClick={onProvider}>
                配置文字服务
              </button>
            ) : !config.enabled ? (
              <button type="button" disabled={saving} onClick={onEnable}>
                启用个性化
              </button>
            ) : !available && alternative ? (
              <button
                type="button"
                disabled={saving}
                onClick={() => {
                  setModeId(alternative.id);
                  reset();
                }}
              >
                切换到{commandName(fromModeId(alternative.id),alternative.name)}
              </button>
            ) : !available ? (
              <button type="button" onClick={onStyle}>
                调整表达习惯
              </button>
            ) : null}
          </div>
        )}
        <div className="personalization-trial-run">
          <span role="status">{comparing ? '正在生成两份成稿…' : '生成两份成稿，复核可能额外计费。'}</span>
          {comparing ? (
            <Button variant="soft" disabled={cancelPending} onClick={() => void cancel()}>
              {cancelPending ? '正在取消…' : '取消对照'}
            </Button>
          ) : (
            <Button
              disabled={!!hint || saving}
              aria-describedby={hint ? 'trial-hint' : undefined}
              onClick={() => void compare()}
            >
              {dirty && config.enabled ? '保存并试写' : '对比整理'}
              <ArrowRightIcon />
            </Button>
          )}
        </div>
        {error && (
          <p className="personalization-error" role="alert">
            {error}
          </p>
        )}
      </section>
      {comparison && (
        <div ref={pendingResult} className="personalization-results">
          <header>
            <h2>试写结果</h2>
            <Button size="1" variant="soft" onClick={onStyle}>
              调整表达习惯
            </Button>
          </header>
          <Comparison
            result={clearDeletedPersonalizationReferences(comparison, desktop.personalizationReferences)}
            feedback={feedback}
            busy={feedbackBusy}
            onFeedback={(verdict) => void rate(verdict)}
          />
        </div>
      )}
    </>
  );
}

function Comparison({
  result,
  feedback,
  busy,
  onFeedback,
}: {
  result: PersonalizationComparison;
  feedback: PersonalizationVerdict | null;
  busy: boolean;
  onFeedback: (verdict: PersonalizationVerdict) => void;
}) {
  const diff = useMemo(
    () => candidateDiff(result.baseline.text ?? '', result.personalized.text ?? ''),
    [result.baseline.text, result.personalized.text],
  );
  const highlight = result.valid && diff.granularity === 'characters';
  const render = (side: 'before' | 'after') =>
    diff.parts.map((part, index) => {
      if (part.kind === 'same') return <Fragment key={index}>{part.text}</Fragment>;
      const content = part[side];
      return content ? (
        <mark key={index} data-linebreak={!content.trim() && content.includes('\n')}>
          {content}
        </mark>
      ) : null;
    });
  return (
    <div className="personalization-comparison">
      <p className="personalization-caption">
        {sceneNames[result.scene]} · {result.provider} · {result.model}
        {highlight ? ' · 差异已高亮' : result.valid && diff.granularity === 'whole' ? ' · 长文本请直接对照阅读' : ''}
      </p>
      <div className="personalization-result-grid">
        {(['baseline', 'personalized'] as const).map((key) => {
          const side = result[key];
          return (
            <article key={key} data-personalized={key === 'personalized'}>
              <header>
                <h3>{key === 'baseline' ? '基础整理' : '个性化整理'}</h3>
                <span>
                  {(
                    {
                      success: '已完成',
                      failed: '失败',
                      timeout: '超时',
                      cancelled: '已取消',
                      fallback: '已回退原文',
                    } as Record<string, string>
                  )[side.status] ?? side.status}
                </span>
              </header>
              {side.text ? (
                <div className="personalization-result-text">
                  {highlight &&
                  side.status === 'success' &&
                  result.baseline.status === 'success' &&
                  result.personalized.status === 'success'
                    ? render(key === 'baseline' ? 'before' : 'after')
                    : side.text}
                </div>
              ) : (
                <p className="personalization-caption">
                  这组没有可展示的结果。{side.errorCode ? `原因：${side.errorCode}` : ''}
                </p>
              )}
            </article>
          );
        })}
      </div>
      {result.identical && result.valid && (
        <p className="personalization-identical">这段内容没有明显差异。可以换一段口述，或调整适用的表达习惯。</p>
      )}
      <PersonalizationReference reference={result.reference} />
      {result.valid && (
        <div className="personalization-rating">
          <span>哪份更符合你的表达？</span>
          {(
            [
              ['better', '画像更符合我'],
              ['same', '差不多'],
              ['worse', '画像变差了'],
            ] as const
          ).map(([value, label]) => (
            <Button
              key={value}
              aria-pressed={feedback === value}
              variant={feedback === value ? 'solid' : 'soft'}
              color={feedback === value ? 'blue' : 'gray'}
              disabled={busy}
              onClick={() => onFeedback(value)}
            >
              {feedback === value && <CheckIcon />}
              {label}
            </Button>
          ))}
          <small>只记录你的评价，不自动改变设置。</small>
        </div>
      )}
    </div>
  );
}
