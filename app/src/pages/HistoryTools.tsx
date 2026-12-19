import { useState } from 'react';
import { Button, Popover, Select } from '@radix-ui/themes';
import { ArrowRightIcon, CalendarIcon, ChevronDownIcon, ClockIcon, MixerHorizontalIcon, TimerIcon } from '@radix-ui/react-icons';
import { useModes } from '../hooks/useModes';
import { builtinModes, legacyModes } from '../modes';
import { localDay } from '../usageActivity';
import { modeLabel, toModeId, type Dictation } from '../model';
import { CopyAction } from '../components/CopyAction';
import { ModeIcon } from '../components/ui';
import { highlightExcerpt } from '../components/HistoryReader';
import type { HistoryFilter } from '../services/contracts';

function dayString(day: number) {
  return new Date(day * 86400000).toISOString().slice(0, 10);
}

export function HistoryFilters({ filter, onChange }: {
  filter: HistoryFilter;
  onChange: (value: HistoryFilter) => void;
}) {
  const { modes } = useModes();
  const [open, setOpen] = useState(false);
  const [day, setDay] = useState('');
  const today = localDay();
  const ranges = [
    { label: '全部日期', fromDate: undefined, throughDate: undefined },
    { label: '今天', fromDate: dayString(today), throughDate: dayString(today) },
    { label: '昨天', fromDate: dayString(today - 1), throughDate: dayString(today - 1) },
    { label: '近 7 天', fromDate: dayString(today - 6), throughDate: dayString(today) },
    { label: '近 30 天', fromDate: dayString(today - 29), throughDate: dayString(today) },
  ];
  const dateLabel = ranges.find(r => r.fromDate === filter.fromDate && r.throughDate === filter.throughDate)?.label;
  const groups = [
    { label: '内置指令', items: builtinModes.map(m => ({ id: toModeId(m.id), name: m.name })) },
    { label: '自定义指令', items: modes },
    { label: '旧版记录', items: legacyModes.map(m => ({ id: toModeId(m.id), name: m.name })) },
  ];
  const selected = groups.flatMap(group => group.items).find(m => m.id === filter.modeId);
  function apply(fromDate?: string, throughDate?: string) {
    setOpen(false);
    onChange({ ...filter, fromDate, throughDate });
  }
  return <div className="history-filters">
    <Popover.Root open={open} onOpenChange={next => {
      if (next) setDay(filter.fromDate === filter.throughDate ? filter.fromDate ?? '' : '');
      setOpen(next);
    }}>
      <Popover.Trigger>
        <button type="button" data-active={Boolean(filter.fromDate)} aria-label={`按日期筛选，${dateLabel ?? filter.fromDate}`}>
          <CalendarIcon /><span>{dateLabel ?? filter.fromDate}</span><ChevronDownIcon />
        </button>
      </Popover.Trigger>
      <Popover.Content size="1" width="222px" align="start" className="history-date-menu" aria-label="按日期筛选">
        {ranges.map(({ label, fromDate, throughDate }) =>
          <button key={label} type="button" aria-pressed={dateLabel === label}
            onClick={() => apply(fromDate, throughDate)}>{label}</button>)}
        <form onSubmit={event => {
          event.preventDefault();
          if (day) apply(day, day);
        }}>
          <label>指定日期<input type="date" value={day} required max={dayString(today)}
            onChange={event => setDay(event.target.value)} /></label>
          <Button size="1" type="submit" disabled={!day}>查看当天记录</Button>
        </form>
      </Popover.Content>
    </Popover.Root>
    <Select.Root value={filter.modeId ?? 'all'} onValueChange={id => onChange({ ...filter, modeId: id === 'all' ? undefined : id })}>
      <Select.Trigger aria-label="按指令筛选" data-active={Boolean(filter.modeId)} variant="ghost">
        <MixerHorizontalIcon /><span>{filter.modeId ? selected?.name ?? '原指令' : '全部指令'}</span>
      </Select.Trigger>
      <Select.Content position="popper" align="start" sideOffset={4} className="history-mode-filter">
        <Select.Item value="all">全部指令</Select.Item>
        {groups.map(group => group.items.length > 0 && <Select.Group key={group.label}>
          <Select.Label>{group.label}</Select.Label>
          {group.items.map(m => <Select.Item key={m.id} value={m.id}>{m.name}</Select.Item>)}
        </Select.Group>)}
      </Select.Content>
    </Select.Root>
  </div>;
}

export function HistoryPaper() {
  return <svg className="history-paper" viewBox="0 0 116 94" fill="none" aria-hidden="true">
    <g transform="rotate(-12 50 47)">
      <rect x="19" y="11" width="54" height="70" rx="8" fill="#87A9FF" stroke="#658BEB" />
      <rect x="21" y="11" width="50" height="65" rx="7" fill="#ABC5FF" />
    </g>
    <g transform="rotate(9 60 45)">
      <rect x="34" y="7" width="56" height="74" rx="8" fill="#D3E2FF" stroke="#A2B9ED"/>
      <rect x="32" y="6" width="56" height="72" rx="8" fill="white" stroke="#B1C6F3"/>
      <path d="M42 20h21" stroke="#3367FF" strokeWidth="4" strokeLinecap="round"/>
      <path d="M42 31h36M42 39h31M42 47h35M42 55h18" stroke="#CEE0FD" strokeWidth="3" strokeLinecap="round"/>
    </g>
    <circle cx="81" cy="66" r="21" fill="#184DCF" />
    <circle cx="81" cy="64" r="20" fill="#386FFF" stroke="#6993FF" strokeWidth="2"/>
    <path d="M81 52v12l8 5" stroke="white" strokeWidth="3.5" strokeLinecap="round" strokeLinejoin="round"/>
  </svg>;
}

// Arrow navigation reads summaries only. A copy always resolves the entire native revision.
export function HistoryPreview({ record, onOpen, keyword }: {
  record: Dictation; onOpen: (id: string) => void; keyword: string;
}) {
  const text = record.current.join('\n\n').trim() || record.title;
  const preview = highlightExcerpt(text, keyword);
  return <section className="history-preview surface" aria-label="口述预览">
    <header className="history-preview-header">
      <div className="history-preview-heading">
        <h2 className="history-preview-title">口述预览</h2>
        <span className="history-preview-mode"><ModeIcon mode={record.mode} />{modeLabel(record)}</span>
      </div>
      <div className="history-record-date">
        <time><ClockIcon />{record.date} {record.time}</time>
        {record.durationSec > 0 && <span><TimerIcon />{record.durationSec >= 60 && `${Math.floor(record.durationSec / 60)} 分 `}{record.durationSec % 60} 秒</span>}
        {!record.previewOnly && <span>{Array.from(text.replace(/\s/g, '')).length.toLocaleString()} 字</span>}
      </div>
      <HistoryPaper />
    </header>
    <div className="history-preview-sheet">
      <p className="history-preview-text">{preview.content}</p>
      {keyword && !preview.hit && <p className="history-preview-hint">摘要中未显示关键词，打开记录查看全文和识别稿。</p>}
      <footer>
        <CopyAction record={record} label="复制全文" allowSummary>
          <Button variant="ghost" color="gray" onClick={() => onOpen(record.id)}>打开记录<ArrowRightIcon /></Button>
        </CopyAction>
      </footer>
    </div>
    <div className="history-key-hints">
      <span><kbd>↑</kbd><kbd>↓</kbd> 浏览记录</span>
      <span><kbd>Enter</kbd> 打开</span>
    </div>
  </section>;
}
