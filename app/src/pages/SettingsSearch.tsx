import { hasPrimaryModifier, primaryAria, primaryModifier } from '../platform';
import { useEffect, useId, useRef, useState } from 'react';
import { ArrowRightIcon, Cross2Icon, MagnifyingGlassIcon } from '@radix-ui/react-icons';
import { Dialog } from '@radix-ui/themes';

// Index labels only. Descriptions and control values can contain user-defined
// rules, service addresses, account names or credentials.
const aliases: Record<string, string> = {
  'microphone-device': '话筒 设备 声音 mic windows',
  'soft-voice-enabled': '小声 轻声 安静 音量',
  'recorder-captions-enabled': '实时转写 浮窗 录音浮块',
  'recognition-language': '语音 口述 中文 英文 自动检测 english',
  'settings-default-mode': '自定义场合 管理场合 模式 快捷指令 智能整理',
  'command-binding-mode': '热键 快捷指令 组合键 Ctrl Shift',
  'delivery-mode': '自动输入 插入 复制 预览',
  'draft-output-language': '英文 翻译 跟随口述 english',
  'input-context-enabled': '上下文 隐私 输入框 选中文本',
  'input-context-excluded-app': '隐私 黑名单 上下文 例外',
  'app-writing-enabled': '应用表达偏好 聊天 浏览器 场景',
  'keep-history': '历史记录 保存 隐私',
  'launch-on-startup': '自启 托盘 登录 windows',
  'provider-asr-provider': '转写 asr',
  'provider-asr-model': '转写 asr',
  'provider-rewrite-provider': '自定义 服务地址 base url llm',
  'provider-rewrite-model': '文字整理 llm',
  'provider-workspace': 'workspace',
  'provider-api-key': '密钥 api key apikey 凭据',
  'provider-rewrite-api-key': '密钥 api key apikey 凭据',
};

interface SettingMatch {
  title: string;
  section: string;
  target: HTMLElement;
  keywords: string;
}

function indexSettings() {
  const entries: SettingMatch[] = [];
  for (const section of document.querySelectorAll('.settings-page .settings-section')) {
    const name = section.querySelector('h2')?.textContent ?? '';
    for (const label of section.querySelectorAll<HTMLLabelElement>('.setting-row-copy label[for]')) {
      const target = document.getElementById(label.htmlFor);
      if (target) entries.push({
        target, title: label.textContent ?? '', section: name, keywords: aliases[target.id] ?? '',
      });
    }
  }
  const extra = [
    ['.shortcut-change', '录音快捷键', '录音与输入', '热键 按键 键盘 alt'],
    ['#input-context-excluded-app', '排除应用', '整理与输出', aliases['input-context-excluded-app']],
    ['.settings-update-actions button', '检查更新', '应用更新', '版本 升级 SpeakMode'],
    ['.settings-footer button', '恢复默认设置', '通用偏好', '重置 还原'],
  ];
  for (const [selector, title, section, keywords] of extra) {
    const target = document.querySelector<HTMLElement>(`.settings-page ${selector}`);
    if (target) entries.push({ target, title, section, keywords });
  }
  // Place rows without a <label> alongside their peers in reading order.
  return entries.sort((a, b) =>
    a.target.compareDocumentPosition(b.target) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1,
  );
}

export function locateSetting(target: HTMLElement) {
  const details = target.closest('details');
  if (details) details.open = true;
  const row = target.closest<HTMLElement>('.setting-row, details, .settings-footer') ?? target;
  // Disabled fields and the reset action are reading destinations only.
  // Opening a large list of exclusions may place the input well below its heading.
  let focus = target;
  if (target.matches(':disabled') || row.matches('.settings-footer')) {
    focus = row.querySelector<HTMLElement>('label, h3, summary, p') ?? row;
    focus.tabIndex = -1;
  }
  const main = row.closest('main');
  const section = row.closest('.settings-section');
  const height = main ? main.clientHeight - parseFloat(getComputedStyle(main).scrollPaddingTop) : window.innerHeight;
  const anchor = row.clientHeight > height / 2 ? focus : row;
  // Keep the heading at the top for early rows. Centering these rows would
  // leave the preceding category selected in the sticky navigation.
  if (section && anchor.getBoundingClientRect().top - section.getBoundingClientRect().top < (height - anchor.clientHeight) / 2) {
    section.scrollIntoView({ block: 'start', behavior: 'instant' });
  } else {
    anchor.scrollIntoView({ block: 'center', behavior: 'instant' });
  }
  focus.focus({ preventScroll: true });
}

export function SettingsSearch() {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [items, setItems] = useState<SettingMatch[]>([]);
  const [selected, setSelected] = useState(0);
  const nextFocus = useRef<HTMLElement | null>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const listId = useId();
  const words = query.toLowerCase().trim().split(/\s+/);
  const matches = items.filter(({ title, section, keywords }) =>
    words.every(word => `${title} ${section} ${keywords}`.toLowerCase().includes(word)),
  ).sort((a, b) => Number(words.every(word => b.title.toLowerCase().includes(word)))
    - Number(words.every(word => a.title.toLowerCase().includes(word))));
  const activeId = matches[selected] ? `${listId}-${selected}` : undefined;

  function changeOpen(show: boolean) {
    if (show) {
      nextFocus.current = null;
      previousFocus.current = document.activeElement as HTMLElement | null;
      setItems(indexSettings());
      setQuery('');
      setSelected(0);
    }
    setOpen(show);
  }
  useEffect(() => {
    function find(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || !hasPrimaryModifier(event) || event.altKey ||
          event.shiftKey || event.key.toLowerCase() !== 'f') return;
      if (input.current) {
        event.preventDefault();
        input.current.select();
        return;
      }
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="listbox"], .shortcut-panel')) return;
      event.preventDefault();
      changeOpen(true);
    }
    window.addEventListener('keydown', find);
    return () => window.removeEventListener('keydown', find);
  }, []);
  useEffect(() => {
    if (open && activeId) document.getElementById(activeId)?.scrollIntoView({ block: 'nearest' });
  }, [activeId, query, open]);

  function choose(match: SettingMatch) {
    nextFocus.current = match.target;
    setOpen(false);
  }
  return <Dialog.Root open={open} onOpenChange={changeOpen}>
    <Dialog.Trigger>
      <button type="button" className="settings-find" aria-label="查找设置" aria-keyshortcuts={primaryAria + "+F"}>
        <MagnifyingGlassIcon aria-hidden="true" /><span>查找设置</span><kbd aria-hidden="true">{primaryModifier} F</kbd>
      </button>
    </Dialog.Trigger>
    <Dialog.Content className="settings-search" maxWidth="480px" align="start"
      onEscapeKeyDown={event => { if (event.isComposing) event.preventDefault(); }}
      onOpenAutoFocus={event => { event.preventDefault(); input.current?.focus(); }}
      onCloseAutoFocus={event => {
        if (nextFocus.current?.isConnected) {
          event.preventDefault();
          locateSetting(nextFocus.current);
        } else if (previousFocus.current?.isConnected && previousFocus.current !== document.body) {
          event.preventDefault();
          previousFocus.current.focus({ preventScroll: true });
        }
        setQuery('');
        setItems([]);
        nextFocus.current = previousFocus.current = null;
      }}>
      <Dialog.Title className="sr-only">查找设置</Dialog.Title>
      <div className="settings-query">
        <MagnifyingGlassIcon aria-hidden="true" />
        <input ref={input} role="combobox" aria-label="搜索设置" aria-expanded="true" aria-controls={listId}
          aria-autocomplete="list" aria-activedescendant={activeId} autoComplete="off" spellCheck={false}
          placeholder="搜索字幕、历史、API Key…" value={query}
          onChange={event => { setQuery(event.target.value); setSelected(0); }}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing || !matches.length) return;
            if (event.key === 'Enter') {
              event.preventDefault();
              choose(matches[selected]);
            } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
              event.preventDefault();
              setSelected((selected + (event.key === 'ArrowDown' ? 1 : -1) + matches.length) % matches.length);
            }
          }} />
        <Dialog.Close><button type="button" aria-label="关闭查找"><Cross2Icon /></button></Dialog.Close>
      </div>
      <div id={listId} role="listbox" aria-label="匹配的设置" className="settings-matches">
        {matches.map((match, index) => <div key={match.title} id={`${listId}-${index}`} role="option"
          aria-selected={index === selected} onClick={() => choose(match)}>
          <span>{match.title}</span><small>{match.section}</small>
          <ArrowRightIcon aria-hidden="true" />
        </div>)}
      </div>
      {!matches.length && <p className="settings-no-matches" role="status">没有匹配的设置，试试更短的关键词。</p>}
      <Dialog.Description className="settings-find-tip">
        <span aria-live="polite">{matches.length} 项设置</span><span>↑ ↓ 选择　Enter 定位</span>
      </Dialog.Description>
    </Dialog.Content>
  </Dialog.Root>;
}
