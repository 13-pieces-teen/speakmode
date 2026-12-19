import { Badge, RadioCards } from '@radix-ui/themes';
import { CheckIcon, ListBulletIcon, MixerHorizontalIcon, TextAlignLeftIcon, Pencil2Icon, ChatBubbleIcon, FileTextIcon, EnvelopeClosedIcon, CodeIcon } from '@radix-ui/react-icons';
import { commandName, type Dictation, type DictationSourceState, type Mode, type ResolvedMode } from '../model';
import { builtinModes, scenarioOptions, isPersonalMode } from '../modes';
import { useModes } from '../hooks/useModes';
import type { WritingReceipt } from '../services/contracts';

export function ModeIcon({ mode }: { mode: Mode }) {
  const Icon = isPersonalMode(mode) ? Pencil2Icon : mode === '自动' ? MixerHorizontalIcon : mode === '结构' || mode === '列成清单' ? ListBulletIcon : mode === '聊天消息' ? ChatBubbleIcon : mode === '文档写作' ? FileTextIcon : mode === '邮件沟通' ? EnvelopeClosedIcon : mode === '技术沟通' || mode === '给 AI 的任务' ? CodeIcon : TextAlignLeftIcon;
  return <Icon aria-hidden="true" />;
}

export function ModeSelector({ value, onChange, initialMode, disabled, label }: {
  value: Mode; onChange: (mode: Mode) => void; initialMode: Mode; disabled: boolean; label: string;
}) {
  const { modes, sessionAvailable } = useModes();
  // Keep legacy options available if the user switches away and back before generating.
  const options = scenarioOptions(initialMode, modes);
  const selected = options.find(option => option.id === value);
  const extras = options.slice(builtinModes.length);
  function renderOption(option: typeof options[number]) {
    const active = option.id === value;
    return <RadioCards.Item className="mode-option" key={option.id} value={option.id}
      disabled={disabled || !sessionAvailable} title={option.name + ' · ' + option.caption}>
      <span className="mode-option-icon"><ModeIcon mode={option.id} /></span>
      <strong>{option.name}</strong>
      {active && <span className="mode-option-check" aria-hidden="true"><CheckIcon /></span>}
    </RadioCards.Item>;
  }
  return <>
    <RadioCards.Root className="mode-selector" size="1" value={value}
      onValueChange={next => onChange(next as Mode)} aria-label={label}>
      <div className="mode-common">{options.slice(0, builtinModes.length).map(renderOption)}</div>
      {extras.length > 0 && <div className="mode-extra">{extras.map(renderOption)}</div>}
    </RadioCards.Root>
    <p className="mode-choice-description" role="status">
      {selected ? <><strong>{selected.name}</strong>{selected.caption}</> : '这条指令已不可用，请重新选择。'}
    </p>
  </>;
}

export function ModeBadge({ mode, resolved, name, sourceState, receipt }: { receipt?:WritingReceipt; mode: Mode; resolved?: ResolvedMode|null; name?: string; sourceState?: DictationSourceState }) {
  const { label } = useModes();
  const sourceLabel = sourceState === 'unprocessed' ? '未整理' : sourceState === 'basic' ? '基础整理' : sourceState === 'source' || sourceState === 'fallback' ? '识别稿' : null;
  return <Badge className="mode-badge" color={sourceLabel ? 'gray' : 'blue'} variant="soft" radius="medium" size="1">
    {sourceLabel ? <TextAlignLeftIcon aria-hidden="true" /> : <ModeIcon mode={mode} />}{sourceLabel ?? commandName(mode,name ?? label(mode))}
  </Badge>;
}

/** Show the actual output text. A Mode label must not invent another list layer. */
export function OutputBlocks({ texts, className = '' }: { texts: string[]; className?: string }) {
  return <div className={`record-text ${className}`.trim()}>
    {texts.map((text, i) => <p key={i}>{text}</p>)}
  </div>;
}

export function RecordText({ record }: { record: Dictation }) {
  return <OutputBlocks texts={record.current} />;
}

export function PageHeading({ title, description }: { title: string; description?: string }) {
  return <header className="page-heading"><h1>{title}</h1>{description && <p>{description}</p>}</header>;
}

