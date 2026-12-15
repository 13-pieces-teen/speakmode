import { useState } from 'react';
import { Button, Select } from '@radix-ui/themes';
import { ChevronDownIcon, CounterClockwiseClockIcon, ReloadIcon } from '@radix-ui/react-icons';
import type { AppWritingScene } from '../appWriting';
import { sceneNames, type PersonalizationVerdict } from '../services/personalization';
import './personalization-stats.css';

interface ReferenceCounts {
  personalized: number;
  selected: number;
  legacyUnknown: number;
  interruptedUnknown: number;
  pending: number;
}

interface Task {
  taskId: string;
  kind: 'normal' | 'preview' | 'comparison';
  status: string;
  scene: AppWritingScene;
  profileId: string | null;
  profileVersion: number;
  personalized: boolean;
  referenceDispatch?: 'notStarted' | 'started' | 'unknown' | null;
  createdAt: string;
  durationMs: number;
  feedback: PersonalizationVerdict | null;
}

export interface Statistics {
  window: 'week' | 'all';
  since: string | null;
  normal: ReferenceCounts & { total: number };
  preview: ReferenceCounts & { total: number };
  comparisons: {
    total: number;
    valid: number;
    failed: number;
    fallback: number;
    cancelled: number;
    pending: number;
    feedback: { better: number; same: number; worse: number; total: number };
  };
  scenes: (ReferenceCounts & { scene: AppWritingScene; count: number })[];
  records: Task[];
}

interface Props {
  stats: Statistics | null;
  error: string;
  loading: boolean;
  period: Statistics['window'];
  onPeriod: (value: Statistics['window']) => void;
  onRetry: () => void;
}

export function PersonalizationStats({ stats, error, loading, period, onPeriod, onRetry }: Props) {
  return (
    <section className="personalization-statistics" aria-labelledby="personalization-stats-title">
      <header>
        <h2 id="personalization-stats-title">使用记录</h2>
        {!error && (
          <button
            type="button"
            className="stats-refresh"
            disabled={loading}
            aria-label="刷新使用记录"
            title="刷新使用记录"
            onClick={onRetry}
          >
            <ReloadIcon aria-hidden="true" />
          </button>
        )}
        <Select.Root value={period} onValueChange={(value) => onPeriod(value as Statistics['window'])}>
          <Select.Trigger variant="ghost" aria-label="统计时间范围" />
          <Select.Content>
            <Select.Item value="week">最近 7 天</Select.Item>
            <Select.Item value="all">全部时间</Select.Item>
          </Select.Content>
        </Select.Root>
      </header>
      {error ? (
        <div role="alert" className="stats-error">
          <span>{error}</span>
          <Button color="gray" variant="soft" onClick={onRetry}>
            重新读取统计
          </Button>
        </div>
      ) : loading || !stats || stats.window !== period ? (
        <p role="status">{loading || stats ? '正在读取统计…' : '还没有使用记录。'}</p>
      ) : (
        <StatisticsView stats={stats} />
      )}
    </section>
  );
}

function StatisticsView({ stats }: { stats: Statistics }) {
  const { normal, preview, comparisons, scenes, records } = stats;
  const { feedback } = comparisons;
  const [panel, setPanel] = useState<'notes' | 'scenes' | 'records' | null>(null);
  if (!normal.total && !preview.total && !comparisons.total && !records.length) {
    return (
      <div className="personalization-metrics" data-empty>
        <CounterClockwiseClockIcon aria-hidden="true" />
        <p>完成口述或试写后，这里会显示使用记录。</p>
      </div>
    );
  }

  function toggle(key: NonNullable<typeof panel>, label: string) {
    return (
      <button
        type="button"
        aria-expanded={panel === key}
        aria-controls="personalization-stats-detail"
        onClick={() => setPanel(panel === key ? null : key)}
      >
        {label}
        <ChevronDownIcon aria-hidden="true" />
      </button>
    );
  }

  return (
    <>
      <div className="personalization-metrics">
        <div>
          <span>已发起含画像请求的普通整理</span>
          <strong>
            {normal.personalized}
            <small> / {normal.total} 次</small>
          </strong>
        </div>
        <div>
          <span>有效对比试写</span>
          <strong>
            {comparisons.valid}
            <small> / {comparisons.total} 次</small>
          </strong>
        </div>
        <div>
          <span>已评价的试写</span>
          <strong>
            {feedback.total}
            <small> 次</small>
          </strong>
        </div>
      </div>
      {feedback.total > 0 && (
        <div className="stats-feedback">
          <span>更符合我 {feedback.better}</span>
          <span>差不多 {feedback.same}</span>
          <span>变差了 {feedback.worse}</span>
        </div>
      )}
      <div className="stats-actions">
        {!!scenes.length && toggle('scenes', '按场合查看普通整理数量')}
        {!!records.length && toggle('records', '近期任务记录')}
        {toggle('notes', '统计说明')}
      </div>
      <div id="personalization-stats-detail" hidden={!panel}>
        {panel === 'notes' && (
          <div className="stats-notes">
            <p>首项的分母为已记录的全部普通整理任务。每次整理只计一次，复核和重试不重复计数。</p>
            <p>“已发起”表示客户端开始发送含画像的请求，不代表服务端收到、模型采用或质量提升。预览与试写分别统计。</p>
            <DispatchSummary kind="normal" counts={normal} />
            <DispatchSummary kind="preview" counts={preview} />
            <div className="stats-breakdown">
              <strong>对比试写</strong>
              <span>失败 {comparisons.failed} 次</span>
              <span>回退 {comparisons.fallback} 次</span>
              <span>取消 {comparisons.cancelled} 次</span>
              <span>进行中 {comparisons.pending} 次</span>
              <span>仅统计 {feedback.total} 次有效试写的明确评价</span>
            </div>
          </div>
        )}
        {panel === 'scenes' && (
          <ul className="stats-scenes">
            {scenes.map((item) => (
              <li key={item.scene}>
                <strong>{sceneNames[item.scene]}</strong>
                <span>
                  {item.personalized} / {item.count} 次已发起含画像请求
                </span>
                <small>
                  已选择画像 {item.selected} 次 · 旧记录发送状态无法核验 {item.legacyUnknown} 次 ·
                  中断任务发送状态无法核验 {item.interruptedUnknown} 次 · 进行中发送状态待确认 {item.pending} 次
                </small>
              </li>
            ))}
          </ul>
        )}
        {panel === 'records' && <RecentTasks records={records} />}
      </div>
    </>
  );
}

function DispatchSummary({ kind, counts }: { kind: 'normal' | 'preview'; counts: Statistics['normal'] }) {
  return (
    <div className="stats-breakdown" data-stat-kind={kind}>
      <strong>{kind === 'normal' ? '普通整理' : '预览'}</strong>
      <span>
        已发起含画像请求 {counts.personalized} / {counts.total} 次
      </span>
      <span>已选择画像 {counts.selected} 次</span>
      <span>旧记录发送状态无法核验 {counts.legacyUnknown} 次</span>
      <span>中断任务发送状态无法核验 {counts.interruptedUnknown} 次</span>
      <span>进行中发送状态待确认 {counts.pending} 次</span>
    </div>
  );
}

const dateTime = new Intl.DateTimeFormat('zh-CN', {
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
});
const taskNames = { normal: '普通整理', preview: '预览', comparison: '对照' };
const taskStatuses: Record<string, string> = {
  started: '进行中',
  success: '完成',
  fallback: '原文回退',
  failed: '失败',
  cancelled: '取消',
};
const pageSize = 10;

function RecentTasks({ records }: { records: Task[] }) {
  const [page, setPage] = useState(0);
  const pages = Math.ceil(records.length / pageSize);
  // Native storage returns all events oldest first. Only copy and render the visible slice.
  const end = records.length - page * pageSize;
  const visible = records.slice(Math.max(0, end - pageSize), end).reverse();
  return (
    <>
      <div className="personalization-records">
        {visible.map((record) => {
          const date = Date.parse(record.createdAt);
          return (
            <div key={record.taskId}>
              <span>
                {taskNames[record.kind]} · {sceneNames[record.scene]} · {taskStatuses[record.status] ?? record.status}
              </span>
              <time dateTime={record.createdAt} title={record.createdAt}>
                {Number.isFinite(date) ? dateTime.format(date) : record.createdAt}
              </time>
              <small>
                画像 v{record.profileVersion} · {referenceDispatchLabel(record)}
              </small>
            </div>
          );
        })}
      </div>
      {pages > 1 && (
        <div className="stats-pager">
          <Button color="gray" variant="soft" disabled={!page} onClick={() => setPage(page - 1)}>
            上一页
          </Button>
          <span role="status">
            {page + 1} / {pages}
          </span>
          <Button color="gray" variant="soft" disabled={page + 1 === pages} onClick={() => setPage(page + 1)}>
            下一页
          </Button>
        </div>
      )}
    </>
  );
}

function referenceDispatchLabel(record: Task) {
  if (!record.personalized) return '未选择画像';
  if (record.referenceDispatch === 'started') return '已发起含画像请求';
  if (record.referenceDispatch === 'notStarted')
    return record.status === 'started' ? '已选画像，发送状态待确认' : '已选画像，未发起含画像请求';
  if (record.referenceDispatch === 'unknown') return '已选画像，中断后发送状态无法核验';
  return '已选画像，发送状态无法核验（旧记录）';
}
