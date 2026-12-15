import { memo, type Ref } from 'react';
import { modeLabel, type Dictation } from '../model';
import { ModeIcon } from './ui';
import './HistoryListItem.css';

interface HistoryListItemProps {
  record: Dictation;
  selected: boolean;
  previewed: boolean;
  keyword: string;
  onSelect: (id: string) => void;
  buttonRef?: Ref<HTMLButtonElement>;
}

// Native summaries usually repeat the start of the text as their title.
// Show one excerpt, keeping a literal search hit in view if we have it.
// A match may also be in the original transcript, outside this summary.
function excerpt(text: string, keyword: string) {
  const hit = keyword && new RegExp(keyword.replace(/[.*+?^$()|[\]{}\\]/g, '\\$&'), 'iu').exec(text);
  if (!hit) return text.slice(0, 160);
  const end = hit.index + hit[0].length;
  const prefix = text.slice(Math.max(0, hit.index - 16), hit.index);
  const context = Array.from(prefix).slice(-8).join('');
  return <>{hit.index > context.length && '…'}{context}<mark>{hit[0]}</mark>{text.slice(end, end + 160)}</>;
}

export const HistoryListItem = memo(function HistoryListItem({ record, selected, previewed, keyword, onSelect, buttonRef }: HistoryListItemProps) {
  const label = modeLabel(record);
  const text = record.current.join(' ').trim().replace(/\s+/g, ' ');
  const title = record.title.trim().replace(/\s+/g, ' ');
  const distinctTitle = title && !text.startsWith(title);
  return (
    <button
      ref={buttonRef}
      type="button"
      className="history-record-button"
      data-selected={selected}
      data-previewed={previewed}
      aria-current={selected ? 'true' : undefined}
      aria-label={`${record.title}，${record.group} ${record.time}，${label}${record.modified ? '，已修改' : ''}`}
      onClick={() => onSelect(record.id)}
    >
      <span className="history-record-meta">
        <time className="history-record-time">{record.time}</time>
        {record.modified && <span className="history-record-modified">已修改</span>}
        <span className="history-record-mode" title={label}>
          <ModeIcon mode={record.mode} /><span>{label}</span>
        </span>
      </span>
      {distinctTitle && <span className="history-record-title">{excerpt(title, keyword)}</span>}
      {text && <span className="history-record-preview">{excerpt(text, keyword)}</span>}
    </button>
  );
});
