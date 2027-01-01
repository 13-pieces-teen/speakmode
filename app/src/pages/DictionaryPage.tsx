import { hasPrimaryModifier, primaryAria, primaryModifier } from '../platform';
import {useCallback, useEffect, useMemo, useRef, useState} from 'react';
import type {ClipboardEvent, KeyboardEvent as ReactKeyboardEvent} from 'react';
import {AlertDialog, Button, Dialog, DropdownMenu, IconButton, TextArea, TextField} from '@radix-ui/themes';
import {ChevronDownIcon, Cross2Icon, DotsHorizontalIcon, DownloadIcon, MagnifyingGlassIcon, Pencil2Icon, PlusIcon, ReaderIcon, TrashIcon} from '@radix-ui/react-icons';
import {useDesktop} from '../services/DesktopProvider';
import {errorMessage} from '../services/bridge';
import type {DictionaryEntry, DictionarySnapshot} from '../services/contracts';
import {dictionaryConflict, dictionaryContextBytes, dictionaryDraftCapacity, dictionaryLimits, dictionarySearchKey, dictionaryTermError, isDictionarySnapshot, parseDictionaryLines} from '../dictionary';
import {useNavigationGuard} from '../components/NavigationGuard';
import {focusInView} from '../components/focusInView';
import {EmptyStateNote} from '../components/EmptyStateNote';
import './dictionary.css';

type Editor = {kind: 'single' | 'bulk'; id?: string; text: string; initialText: string; version: number; conflict: boolean};
type DeleteIntent = {entry: DictionaryEntry; version: number; conflict: boolean};
const graphemes = new Intl.Segmenter(undefined, {granularity: 'grapheme'});
const sortLabels = {default: '默认顺序', recent: '最近修改', name: '拼音排序', space: '占用空间'};
type SortKey = keyof typeof sortLabels;
const byName = new Intl.Collator('zh-CN', {numeric: true, sensitivity: 'base'});
const modifiedDate = new Intl.DateTimeFormat('zh-CN', {dateStyle: 'medium'});
const utf8 = new TextEncoder();

// In a non-empty list a term takes up its JSON representation and one comma.
// Removing the final entry also removes the prompt and brackets.
function entryBytes(entry: DictionaryEntry, total: number) {
  return total === 1 ? dictionaryContextBytes([entry.term]) : utf8.encode(JSON.stringify(entry.term)).length + 1;
}

function visibleEntries(entries: DictionaryEntry[], search: string, sort: SortKey) {
  const matches = search ? entries.filter(entry => dictionarySearchKey(entry.term).includes(search)) : entries;
  if (sort === 'default') return matches;
  const score = (entry: DictionaryEntry) => sort === 'space' ? entryBytes(entry, entries.length) : Date.parse(entry.updatedAt) || 0;
  if (sort === 'name') return [...matches].sort((a, b) => byName.compare(a.term, b.term));
  return matches.map(entry => ({entry, score: score(entry)})).sort((a, b) => b.score - a.score).map(row => row.entry);
}

// Map the normalized match back to the original graphemes, e.g. ﬃ, a combining
// accent or a full-width form. Never change the spelling shown to the user.
function highlightTerm(term: string, search: string) {
  if (!search) return term;
  const start = dictionarySearchKey(term).indexOf(search);
  if (start < 0) return term;
  let offset = 0, from = 0;
  for (const {segment, index} of graphemes.segment(term)) {
    if (offset <= start) from = index;
    offset += dictionarySearchKey(segment).length;
    if (offset >= start + search.length) {
      const end = index + segment.length;
      return <>{term.slice(0, from)}<mark>{term.slice(from, end)}</mark>{term.slice(end)}</>;
    }
  }
  return term;
}

// This local hint is intentionally limited to exact matches. Native folding
// remains authoritative; pass every line to the application unchanged.
function BatchPreview({entries, terms}: {entries: DictionaryEntry[]; terms: string[]}) {
  const seen = new Set(entries.map(entry => entry.term));
  const duplicates: string[] = [];
  for (const term of terms) {
    if (seen.has(term)) duplicates.push(term);
    seen.add(term);
  }
  return (
    <div className="dictionary-batch-preview">
      <strong role="status">预计新增 {terms.length - duplicates.length} 条 · 完全重复 {duplicates.length} 条</strong>
      {duplicates.length > 0 && <p title={duplicates.join('、')}>重复行含 {duplicates.slice(0, 3).join('、')}{duplicates.length > 3 && ' 等'}</p>}
      <p>保存时还会合并大小写等写法不同的重复词。</p>
    </div>
  );
}

function DictionaryBook() {
  return (
    <svg className="dictionary-book" viewBox="0 0 92 78" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id="dictionary-cover" x1="12" y1="4" x2="69" y2="50" gradientUnits="userSpaceOnUse">
          <stop stopColor="#83a9ff"/><stop offset=".55" stopColor="#477aff"/><stop offset="1" stopColor="#2f58de"/>
        </linearGradient>
      </defs>
      <g transform="translate(16 1) rotate(14 30 37)">
        <path d="M10 13 57 5l2 54a3 3 0 0 1-2 3L13 70q-9 1-9-6V20q0-6 6-7Z" fill="#1c42b1"/>
        <path d="M12 59 56 51v9l-44 8q-5 .5-5-4t5-5Z" fill="#fff"/>
        <path d="m12 64 44-8m-42 10 42-8" stroke="#c8d4ea" strokeWidth="1.2"/>
        <path d="m37 59 8-1v12l-4-2-4 4Z" fill="#f7b448"/>
        <path d="M4 63V17q0-6 7-7l44-8q3-.5 3 3v45q0 3-3 3l-44 8q-5 0-7 2Z" fill="url(#dictionary-cover)"/>
        <path d="M12 10v50" stroke="#295add" strokeWidth="2"/>
        <path d="M14 10v49" stroke="#fff" strokeOpacity=".28"/>
        <path d="m26 43 9-24 10 20m-16-4 13-2" stroke="white" strokeWidth="3.4" strokeLinecap="round" strokeLinejoin="round"/>
      </g>
    </svg>
  );
}

export function DictionaryPage() {
  const {available, dictionary, command, acceptDictionary} = useDesktop();
  const navigation = useNavigationGuard();
  const [query, setQuery] = useState('');
  const [sort, setSort] = useState<SortKey>('default');
  const [editor, setEditor] = useState<Editor | null>(null);
  const [deleteIntent, setDeleteIntent] = useState<DeleteIntent | null>(null);
  const [loading, setLoading] = useState(available);
  const [busy, setBusy] = useState(false);
  const [importingTypeless, setImportingTypeless] = useState(false);
  const [readError, setReadError] = useState('');
  const [actionError, setActionError] = useState('');
  const [notice, setNotice] = useState('');
  const [triedSave, setTriedSave] = useState(false);
  const mounted = useRef(false), readRun = useRef(0), actionPending = useRef(false);
  const input = useRef<HTMLInputElement>(null), bulkInput = useRef<HTMLTextAreaElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const library = useRef<HTMLElement>(null);
  const listHeading = useRef<HTMLHeadingElement>(null), searchInput = useRef<HTMLInputElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const editButtons = useRef(new Map<string, HTMLButtonElement>()), deleteButtons = useRef(new Map<string, HTMLButtonElement>());
  const keepButton = useRef<HTMLButtonElement>(null), editorOrigin = useRef<HTMLElement | null>(null);
  const snapshotRef = useRef(dictionary);
  snapshotRef.current = dictionary;
  const dirty = Boolean(editor && editor.text !== editor.initialText);
  const entries = dictionary?.entries ?? [];
  const usedBytes = useMemo(() => dictionaryContextBytes(entries.map(entry => entry.term)), [entries]);
  const search = dictionarySearchKey(query.trim());
  const filtered = useMemo(() => visibleEntries(entries, search, sort), [entries, search, sort]);
  const exactMatch = search ? filtered.find(entry => dictionarySearchKey(entry.term) === search) : undefined;
  const canAddSearch = Boolean(search && !exactMatch && !dictionaryTermError(query));
  const batch = parseDictionaryLines(editor?.text ?? '');
  const validation = editor?.kind === 'bulk' ? batch.error : dictionaryTermError(editor?.text ?? '');
  const showValidation = Boolean(validation && (triedSave || editor?.text.trim()));
  const draftCapacity = editor && !validation ? dictionaryDraftCapacity(entries, editor.kind === 'bulk' ? {kind: 'bulk', terms: batch.terms} : {kind: 'single', id: editor.id, text: editor.text}) : null;
  const editorStale = Boolean(editor && dictionary && editor.version !== dictionary.version);
  const draftKey = editor?.kind === 'single' && !validation && dictionarySearchKey(editor.text.trim());
  const matchingTerm = draftKey && entries.find(entry => entry.id !== editor?.id && dictionarySearchKey(entry.term) === draftKey);

  const read = useCallback(async (): Promise<DictionarySnapshot | null> => {
    if (!available) return null;
    const run = ++readRun.current;
    setLoading(true); setReadError('');
    try {
      const next = await command<DictionarySnapshot>('dictionary.list');
      if (!isDictionarySnapshot(next)) throw new Error('未收到有效的词库，请重新读取。');
      if (mounted.current && run === readRun.current) acceptDictionary(next);
      return next;
    } catch (error) {
      if (mounted.current && run === readRun.current) setReadError(errorMessage(error));
      return null;
    } finally {if (mounted.current && run === readRun.current) setLoading(false);}
  }, [available, command, acceptDictionary]);

  useEffect(() => {
    mounted.current = true;
    void read();
    return () => {mounted.current = false; readRun.current++; navigation.register(null);};
  }, [read, navigation.register]);
  useEffect(() => {
    if (editor) requestAnimationFrame(() => {if (mounted.current) focusInView(editor.kind === 'bulk' ? bulkInput.current : input.current);});
  }, [editor?.kind, editor?.id]);
  useEffect(() => {
    if (editor || deleteIntent || !searchInput.current) return;
    function find(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey ||
          !hasPrimaryModifier(event) || event.key.toLowerCase() !== 'f' ||
          document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"]')) return;
      event.preventDefault();
      focusInView(searchInput.current);
      searchInput.current?.select();
    }
    window.addEventListener('keydown', find);
    return () => window.removeEventListener('keydown', find);
  }, [editor, deleteIntent]);

  const save = useCallback(async () => {
    if (!available || actionPending.current || !editor) return;
    setTriedSave(true);
    const parsed = parseDictionaryLines(editor.text);
    const invalid = editor.kind === 'bulk' ? parsed.error : dictionaryTermError(editor.text);
    if (invalid) {focusInView(editor.kind === 'bulk' ? bulkInput.current : input.current); throw new Error(invalid);}
    actionPending.current = true; setBusy(true); setActionError(''); setNotice('');
    const beforeCount = snapshotRef.current?.entries.length ?? 0;
    try {
      const next = await command<DictionarySnapshot>(editor.kind === 'bulk' ? 'dictionary.import' : 'dictionary.save', {
        ...(editor.kind === 'bulk' ? {terms: parsed.terms} : {draft: {id: editor.id ?? null, term: editor.text.trim()}}),
        expectedVersion: editor.version,
      });
      if (!isDictionarySnapshot(next)) throw new Error('保存结果未能确认，请重新读取词库后核对。');
      if (!mounted.current) return;
      snapshotRef.current = next;
      acceptDictionary(next); setEditor(null); setTriedSave(false);
      const added = Math.max(0, next.entries.length - beforeCount);
      setNotice(editor.kind === 'bulk' ? `已添加 ${added} 个词条，跳过 ${parsed.terms.length - added} 个重复词条。下次录音生效。` : next.version === editor.version ? editor.id ? '词条未改变，无需更新。' : '词条已存在，未重复添加。' : editor.id ? '词条已更新，下次录音生效。' : '词条已添加，下次录音生效。');
      requestAnimationFrame(() => {
        // A new keyboard action may already have moved focus since the dialog closed.
        if (!mounted.current || document.activeElement !== document.body) return;
        focusInView(editorOrigin.current?.isConnected ? editorOrigin.current : searchInput.current ?? heading.current);
      });
    } catch (error) {
      if (dictionaryConflict(error)) {
        const refreshed = await read();
        if (mounted.current) {
          setEditor(current => current ? {...current, version: refreshed?.version ?? current.version, conflict: true} : current);
          setActionError(refreshed ? '词库已变化，已重新读取。草稿仍保留，请核对后重试。' : '词库已变化，草稿仍保留。请先重新读取，再核对后重试。');
        }
      } else if (mounted.current) setActionError(errorMessage(error));
      throw error;
    } finally {actionPending.current = false; if (mounted.current) setBusy(false);}
  }, [available, editor, command, acceptDictionary, read]);

  useEffect(() => {
    navigation.register({dirty: dirty || busy, pending: busy, save, discard: () => setEditor(null)});
    return () => navigation.register(null);
  }, [navigation.register, dirty, busy, save]);

  function focusAfterRender(resolve: () => HTMLElement | null | undefined) {
    requestAnimationFrame(() => {
      if (!mounted.current) return;
      const target = resolve();
      focusInView(target?.isConnected ? target : listHeading.current);
    });
  }
  function openEditor(kind: Editor['kind'], entry?: DictionaryEntry, trigger?: HTMLElement, prefill = '') {
    if (!dictionary || busy) return;
    navigation.request(() => {
      const current = snapshotRef.current;
      if (!current) return;
      const currentEntry = entry ? current.entries.find(item => item.id === entry.id) : undefined;
      if (entry && !currentEntry) {setNotice('此词条已不在当前词库中。'); return;}
      if (!editor) editorOrigin.current = trigger ?? (entry ? editButtons.current.get(entry.id) : addButton.current) ?? null;
      const initialText = currentEntry?.term ?? prefill;
      setEditor({kind, id: currentEntry?.id, text: initialText, initialText, version: current.version, conflict: false});
      setDeleteIntent(null); setActionError(''); setNotice(''); setTriedSave(false);
    });
  }
  function closeEditor() {if (!busy) navigation.request(() => {setEditor(null); setActionError(''); setTriedSave(false); focusAfterRender(() => editorOrigin.current);});}
  function pasteWords(event: ClipboardEvent<HTMLInputElement>) {
    if (!editor || busy) return;
    const pasted = event.clipboardData.getData('text/plain').replace(/\r\n?/g, '\n');
    if (!pasted.trim().includes('\n')) return;
    event.preventDefault();
    if (editor.id) {
      setActionError('编辑时只能粘贴一个词条。添加多个词请用「批量添加」。');
      return;
    }
    const {selectionStart, selectionEnd} = event.currentTarget;
    const before = editor.text.slice(0, selectionStart ?? editor.text.length);
    const after = editor.text.slice(selectionEnd ?? editor.text.length);
    const text = [before, pasted, after].filter(Boolean).join('\n');
    setEditor({...editor, kind: 'bulk', text, initialText: ''});
    setActionError('');
    setTriedSave(false);
  }
  function showFirstRow() {
    // A sticky toolbar may still be halfway down a long list after filtering.
    const root = library.current;
    const scroller = root?.closest('.app-main');
    if (root && scroller && root.getBoundingClientRect().top < scroller.getBoundingClientRect().top) {
      root.scrollIntoView({block: 'start'});
    }
  }
  function moveInGrid(event: ReactKeyboardEvent<HTMLButtonElement>, index: number) {
    if (event.ctrlKey || event.altKey || event.metaKey || event.shiftKey || event.nativeEvent.isComposing) return;
    const grid = event.currentTarget.closest('.dictionary-list');
    if (!grid || !['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    const columns = getComputedStyle(grid).gridTemplateColumns.split(' ').length;
    const next = {ArrowUp: index - columns, ArrowDown: index + columns, ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: filtered.length - 1}[event.key];
    if (next === undefined) return;
    event.preventDefault();
    if (next < 0) focusInView(searchInput.current);
    else if (filtered[next]) focusInView(editButtons.current.get(filtered[next].id) ?? null);
  }
  function closeDelete() {
    if (busy) return;
    const id = deleteIntent?.entry.id;
    setDeleteIntent(null); setActionError('');
    focusAfterRender(() => id ? deleteButtons.current.get(id) : listHeading.current);
  }
  async function reload() {
    const refreshed = await read();
    if (!mounted.current || !refreshed) return;
    setEditor(current => current?.conflict ? {...current, version: refreshed.version} : current);
  }
  async function importTypeless() {
    const before = snapshotRef.current;
    if (!available || actionPending.current || !before || editor || deleteIntent) return;
    actionPending.current = true;
    setBusy(true); setImportingTypeless(true); setActionError(''); setNotice('');
    try {
      const next = await command<DictionarySnapshot>('dictionary.importTypeless', {expectedVersion: before.version});
      if (!isDictionarySnapshot(next)) throw new Error('导入结果未能确认，请重新读取词库后核对。');
      if (!mounted.current) return;
      snapshotRef.current = next;
      acceptDictionary(next);
      const added = Math.max(0, next.entries.length - before.entries.length);
      setNotice(added ? `已从 Typeless 导入 ${added} 个新词，重复词已跳过。下次录音生效。` : 'Typeless 中的词汇已在词典里，无需重复导入。');
    } catch (error) {
      if (dictionaryConflict(error)) {
        const refreshed = await read();
        if (mounted.current) setActionError(refreshed ? '词库已更新，请再次点击导入。已有词汇会自动跳过。' : '词库已变化，请重新读取后再导入。');
      } else if (mounted.current) setActionError(errorMessage(error));
    } finally {
      actionPending.current = false;
      if (mounted.current) {setBusy(false); setImportingTypeless(false);}
    }
  }
  async function remove() {
    if (!available || actionPending.current || !deleteIntent) return;
    const deletedIndex = filtered.findIndex(entry => entry.id === deleteIntent.entry.id);
    const adjacentIds = [...filtered.slice(deletedIndex + 1), ...filtered.slice(0, deletedIndex).reverse()].map(entry => entry.id);
    actionPending.current = true; setBusy(true); setActionError(''); setNotice('');
    try {
      const next = await command<DictionarySnapshot>('dictionary.delete', {entryId: deleteIntent.entry.id, expectedVersion: deleteIntent.version});
      if (!isDictionarySnapshot(next)) throw new Error('删除结果未能确认，请重新读取词库后核对。');
      if (!mounted.current) return;
      acceptDictionary(next); setDeleteIntent(null); setNotice('词条已删除，下次录音不再使用。');
      focusAfterRender(() => adjacentIds.map(id => editButtons.current.get(id)).find(Boolean) ?? listHeading.current);
    } catch (error) {
      if (dictionaryConflict(error)) {
        const refreshed = await read();
        if (mounted.current) {
          const latest = refreshed?.entries.find(entry => entry.id === deleteIntent.entry.id);
          setDeleteIntent(latest && refreshed ? {entry: latest, version: refreshed.version, conflict: true} : null);
          if (!latest) focusAfterRender(() => adjacentIds.map(id => editButtons.current.get(id)).find(Boolean) ?? listHeading.current);
          setActionError(refreshed ? latest ? '词库已变化，已重新读取。请核对当前词条后再删除。' : '此词条已不在当前词库中。' : '词库已变化，请先重新读取后再删除。');
        }
      } else if (mounted.current) setActionError(errorMessage(error));
    } finally {actionPending.current = false; if (mounted.current) setBusy(false);}
  }

  const capacityWarning = Boolean(draftCapacity && (draftCapacity.remainingBytes < 0 || draftCapacity.entries > dictionaryLimits.entries));
  const capacityNotice = dictionary && (usedBytes >= 3200 || entries.length >= 180);
  const editorDescription = editor?.kind === 'bulk' ? '每行一个词，重复词会自动跳过。' : editor?.id ? '保留你希望识别出的拼写。' : '输入一个词，或粘贴多行自动转为批量添加。';
  const readFailure = readError && <div className="dictionary-error" role="alert"><p>{readError}</p><Button variant="soft" color="gray" disabled={loading || busy} onClick={() => void reload()}>重新读取</Button></div>;

  return <div className="dictionary-page">
    <header className="dictionary-heading">
      <div className="page-heading"><h1 ref={heading} tabIndex={-1}>个人词典</h1><p>让语音识别更熟悉你常用的人名和术语。</p></div>
      <div className="dictionary-heading-actions">
        <Button className="dictionary-import" variant="soft" color="gray" loading={importingTypeless} aria-label={importingTypeless ? '正在导入 Typeless 词汇' : '导入 Typeless'} aria-busy={importingTypeless} title="读取本机缓存的 Typeless 词汇；如刚修改过词典，请先在 Typeless 中打开词典页。" disabled={!available || !dictionary || busy || Boolean(editor || deleteIntent)} onClick={() => void importTypeless()}><DownloadIcon/>{importingTypeless ? '正在导入…' : '导入 Typeless'}</Button>
        <Button ref={addButton} className="dictionary-add sm-tactile" disabled={!available || !dictionary || busy} onClick={event => openEditor('single', undefined, event?.currentTarget)}><PlusIcon/>新词</Button>
      </div>
    </header>
    <p className="dictionary-notice" role="status" aria-live="polite">{notice}</p>
    {!available && <p className="dictionary-help" role="status">在桌面应用中添加和管理词汇。</p>}
    {!editor && !deleteIntent && readFailure}
    {!editor && !deleteIntent && actionError && <p className="dictionary-error" role="alert">{actionError}</p>}

    <div className="dictionary-workspace">
      <section ref={library} className="dictionary-library" aria-labelledby="dictionary-list-title" aria-busy={loading || busy}>
        <div className="dictionary-list-toolbar">
          <h2 ref={listHeading} tabIndex={-1} id="dictionary-list-title" aria-live="polite" aria-atomic="true">{search ? '搜索结果' : '全部词条'}<span>{dictionary ? filtered.length : '—'}</span></h2>
          <TextField.Root className="dictionary-search" ref={searchInput} aria-label="搜索词条" aria-keyshortcuts={primaryAria + "+F"} aria-description="按向下键进入结果，用方向键选词。没有结果时按回车添加。" value={query} placeholder="搜索词条" onChange={event => {showFirstRow(); setQuery(event.target.value);}}
            onKeyDown={event => {
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              if (event.key === 'Escape' && query) {event.preventDefault(); showFirstRow(); setQuery('');}
              if (event.key === 'ArrowDown' && filtered.length) {event.preventDefault(); focusInView(editButtons.current.get(filtered[0].id) ?? null);}
              if (event.key === 'Enter' && search && !busy && available) {
                event.preventDefault();
                if (exactMatch || filtered.length === 1) openEditor('single', exactMatch ?? filtered[0], event.currentTarget);
                else if (!filtered.length && canAddSearch) openEditor('single', undefined, event.currentTarget, query.trim());
                else if (filtered.length) focusInView(editButtons.current.get(filtered[0].id) ?? null);
              }
            }}>
            <TextField.Slot><MagnifyingGlassIcon/></TextField.Slot>
            {!query && <TextField.Slot side="right"><kbd aria-hidden="true">{primaryModifier} + F</kbd></TextField.Slot>}
            {query && <TextField.Slot side="right"><IconButton size="1" variant="ghost" color="gray" aria-label="清除搜索" onClick={() => {showFirstRow(); setQuery(''); focusAfterRender(() => searchInput.current);}}><Cross2Icon/></IconButton></TextField.Slot>}
          </TextField.Root>
          {dictionary && <DropdownMenu.Root>
            <DropdownMenu.Trigger>
              <Button variant="ghost" color="gray" className="dictionary-sort" aria-label={'词条排序，' + sortLabels[sort]}>
                {sortLabels[sort]}<ChevronDownIcon/>
              </Button>
            </DropdownMenu.Trigger>
            <DropdownMenu.Content size="2" align="end">
              <DropdownMenu.RadioGroup value={sort} onValueChange={next => {showFirstRow(); setSort(next as SortKey);}}>
                {(Object.keys(sortLabels) as SortKey[]).map(key => (
                  <DropdownMenu.RadioItem key={key} value={key}>{sortLabels[key]}</DropdownMenu.RadioItem>
                ))}
              </DropdownMenu.RadioGroup>
            </DropdownMenu.Content>
          </DropdownMenu.Root>}
        </div>
        {canAddSearch && filtered.length > 0 && <button type="button" className="dictionary-add-search" disabled={!available || busy} onClick={event => openEditor('single', undefined, event.currentTarget, query.trim())}>
          <PlusIcon/> <span>添加“{query.trim()}”</span>
        </button>}
        <div className="dictionary-results">
          {loading && !dictionary ? <div className="dictionary-empty" role="status"><p>正在读取词库…</p></div>
            : !dictionary ? <div className="dictionary-empty" role="status"><ReaderIcon/><h3>{available ? '暂时无法显示词库' : '词汇会保存在桌面应用中'}</h3><p>{available ? '重新读取后，你的词条会出现在这里。' : '打开 SpeakMode，即可查看和添加常用词。'}</p></div>
            : filtered.length === 0 ? <div className="dictionary-empty" role="status">
              {search ? <span className="dictionary-empty-icon"><MagnifyingGlassIcon/></span> : <EmptyStateNote variant="dictionary"/>}
              <h3>{search ? '没有找到这个词条' : '从一个常用词开始'}</h3>
              <p>{search ? dictionaryTermError(query) ? '换个关键词试试，或清除搜索。' : '可以将“' + query.trim() + '”添加到词典。' : '人名、产品名、专业术语，都可以放在这里。'}</p>
              <div className="dictionary-actions">
                {search && <Button variant="soft" color="gray" onClick={() => {setQuery(''); focusAfterRender(() => searchInput.current);}}>清除搜索</Button>}
                {(!search || !dictionaryTermError(query)) && <Button className="sm-tactile" variant="soft" disabled={!available || busy} onClick={event => openEditor('single', undefined, event?.currentTarget, query.trim())}><PlusIcon/>{search ? '添加这个词' : '添加第一个词条'}</Button>}
              </div>
            </div>
            : <ul className="dictionary-list">{filtered.map((entry, index) => <li key={entry.id} className="dictionary-row">
              <button className="dictionary-word" ref={element => {if (element) editButtons.current.set(entry.id, element); else editButtons.current.delete(entry.id);}}
                disabled={!available || busy} aria-label={'编辑词条 ' + entry.term} title={entry.term}
                aria-describedby={sort === 'space' || (sort === 'recent' && Number.isFinite(Date.parse(entry.updatedAt))) ? 'dictionary-info-' + index : undefined}
                onClick={event => openEditor('single', entry, event?.currentTarget)} onKeyDown={event => moveInGrid(event, index)}>
                <span className="dictionary-word-mark" aria-hidden="true"><span>{graphemes.segment(entry.term).containing(0)?.segment}</span><Pencil2Icon/></span>
                <span className="dictionary-word-body">
                  <span className="dictionary-word-text">{highlightTerm(entry.term, search)}</span>
                  {sort === 'recent' && Number.isFinite(Date.parse(entry.updatedAt)) && <time id={'dictionary-info-' + index} dateTime={entry.updatedAt}>{modifiedDate.format(Date.parse(entry.updatedAt))}</time>}
                  {sort === 'space' && <span id={'dictionary-info-' + index} className="dictionary-entry-bytes">{entryBytes(entry, entries.length)} 字节</span>}
                </span>
              </button>
              <DropdownMenu.Root>
                <DropdownMenu.Trigger><IconButton className="dictionary-word-menu" ref={element => {if (element) deleteButtons.current.set(entry.id, element); else deleteButtons.current.delete(entry.id);}} variant="ghost" color="gray" disabled={!available || busy} aria-label={'词条操作 ' + entry.term}><DotsHorizontalIcon/></IconButton></DropdownMenu.Trigger>
                <DropdownMenu.Content align="end" size="2">
                  <DropdownMenu.Item onSelect={() => openEditor('single', entry, deleteButtons.current.get(entry.id))}><Pencil2Icon/>编辑词条</DropdownMenu.Item>
                  <DropdownMenu.Separator/>
                  <DropdownMenu.Item color="red" onSelect={() => {if (!dictionary || busy) return; setDeleteIntent({entry, version: dictionary.version, conflict: false}); setActionError('');}}><TrashIcon/>删除词条</DropdownMenu.Item>
                </DropdownMenu.Content>
              </DropdownMenu.Root>
            </li>)}</ul>}
        </div>
      </section>
      {dictionary && <aside className="dictionary-library-footer" aria-label="词库管理">
        <div className="dictionary-budget" data-warning={Boolean(capacityNotice)}>
          <DictionaryBook/>
          <h2>词库用量</h2>
          <p>下次录音生效</p>
          <div className="dictionary-meters">
            <div className="dictionary-capacity">
              <div className="dictionary-capacity-label"><span>词条</span><span><strong>{entries.length}</strong> / {dictionaryLimits.entries}</span></div>
              <meter aria-label="词条数量" min={0} max={dictionaryLimits.entries} value={entries.length}/>
            </div>
            <div className="dictionary-capacity">
              <div className="dictionary-capacity-label"><span>字节</span><span><strong>{usedBytes}</strong> / {dictionaryLimits.contextBytes}</span></div>
              <meter aria-label="词库容量" min={0} max={dictionaryLimits.contextBytes} value={usedBytes}/>
            </div>
          </div>
          {capacityNotice && <p className="dictionary-budget-warning">词库接近上限，可以按占用空间排序，整理较长的词条。</p>}
          <details className="dictionary-library-details"><summary>词库说明</summary><div className="dictionary-library-notes">
            <p>词条作为提示提交给当前语音识别服务，不会强制替换结果，也不会自动从历史中添加。</p>
            <p>从 Typeless 导入会读取本机最近缓存的词汇，原词库保持不变。如刚修改过 Typeless 词典，请先打开它的词典页更新，再回来导入。</p>
            <p>每条最多 {dictionaryLimits.termScalars} 字符，还可用 {Math.max(0, dictionaryLimits.contextBytes - usedBytes)} 字节。容量包含词汇和必要的提示格式。</p>
          </div></details>
        </div>
        <div className="dictionary-batch">
          <h2>一次添加多个词</h2>
          <p>每行一个词，可预览重复项。</p>
          <Button disabled={!available || busy} onClick={event => openEditor('bulk', undefined, event.currentTarget)}><PlusIcon/>批量添加</Button>
        </div>
      </aside>}
    </div>

    <Dialog.Root open={Boolean(editor)} onOpenChange={open => {if (!open) closeEditor();}}>
      <Dialog.Content className="dictionary-editor" maxWidth="520px" aria-busy={busy} onOpenAutoFocus={event => {event.preventDefault(); focusAfterRender(() => editor?.kind === 'bulk' ? bulkInput.current : input.current);}} onCloseAutoFocus={event => event.preventDefault()} onInteractOutside={event => {if (busy) event.preventDefault();}} onEscapeKeyDown={event => {if (busy) event.preventDefault();}}>
        {editor && <>
          <Dialog.Title>{editor.kind === 'bulk' ? '批量添加' : editor.id ? '编辑词条' : '添加到词典'}</Dialog.Title>
          <Dialog.Description className="dictionary-dialog-description">{editorDescription}</Dialog.Description>
          <form noValidate onSubmit={event => {event.preventDefault(); void save().catch(() => {});}} onKeyDown={event => {
            if (event.target === bulkInput.current && hasPrimaryModifier(event) && event.key === 'Enter' && !event.nativeEvent.isComposing && event.keyCode !== 229) {
              event.preventDefault();
              if (!busy && editor.text.trim()) event.currentTarget.requestSubmit();
            }
          }}>
            <label className="dictionary-field-label" htmlFor="dictionary-term">{editor.kind === 'bulk' ? '每行一个词条' : '词条'}</label>
            {editor.kind === 'bulk' ? (
              <TextArea ref={bulkInput} id="dictionary-term" value={editor.text} disabled={busy} placeholder={'SpeakMode\n人机交互\nPolyU'} rows={5}
                aria-invalid={showValidation} aria-describedby={'dictionary-field-help' + (showValidation ? ' dictionary-field-error' : '')}
                onChange={event => {setEditor({...editor, text: event.target.value}); setTriedSave(false); setActionError('');}}/>
            ) : (
              <TextField.Root ref={input} id="dictionary-term" value={editor.text} disabled={busy} onPaste={pasteWords} placeholder="输入新词，例如 SpeakMode"
                aria-invalid={showValidation} aria-describedby={'dictionary-field-help' + (showValidation ? ' dictionary-field-error' : '')}
                onChange={event => {setEditor({...editor, text: event.target.value}); setTriedSave(false); setActionError('');}}/>
            )}
            <div className="dictionary-field-meta">
              <p id="dictionary-field-help">{editor.kind === 'bulk' ? `${primaryModifier} + Enter 整批保存` : '保留原有拼写与大小写。'}</p>
              <span>{editor.kind === 'bulk' ? batch.terms.length + ' / ' + dictionaryLimits.entries + ' 行' : Array.from(editor.text.trim()).length + ' / ' + dictionaryLimits.termScalars}</span>
            </div>
            {showValidation && <p id="dictionary-field-error" className="dictionary-field-error" role="alert">{validation}</p>}
            {editor.kind === 'bulk' && !validation && <BatchPreview entries={entries} terms={batch.terms}/>}
            {matchingTerm && <p className="dictionary-current-value" role="status">词库中已有相近的写法“{matchingTerm.term}”。保存时会检查是否重复。</p>}
            {editorStale && <p className="dictionary-field-error" role="alert">词库已更新，保存时会核对最新版本。</p>}
            {editor.conflict && editor.id && <p className="dictionary-current-value">{dictionary?.entries.find(entry => entry.id === editor.id) ? '当前已保存：' + dictionary.entries.find(entry => entry.id === editor.id)!.term : '此词条已被删除。草稿仍保留，可复制后重新添加。'}</p>}
            {readFailure}
            {actionError && <p className="dictionary-error" role="alert">{actionError}</p>}
            {draftCapacity && <details className={'dictionary-capacity-details' + (capacityWarning ? ' is-warning' : '')} open={capacityWarning || undefined}>
              <summary>{capacityWarning ? '容量可能不足' : '容量详情'}</summary>
              <div className="dictionary-draft-capacity" id="dictionary-capacity-help">
                <div className="dictionary-capacity-label"><span>草稿容量上限 {draftCapacity.bytes} / {dictionaryLimits.contextBytes} 字节</span><span>{draftCapacity.remainingBytes < 0 ? '可能超出 ' + -draftCapacity.remainingBytes + ' 字节' : '至少剩余 ' + draftCapacity.remainingBytes + ' 字节'}</span></div>
                <p>{editor.kind === 'bulk' ? '已计入现有词库。重复词尚未合并，实际占用可能更少。' : '已计入现有词库，编辑时会扣除原词条。'}{draftCapacity.entries > dictionaryLimits.entries && ' 合并前 ' + draftCapacity.entries + ' 条，最多可保存 ' + dictionaryLimits.entries + ' 条。'}{capacityWarning && ' 可以缩短词条，或保存交由应用核对；超限时不会部分保存。'}</p>
              </div>
            </details>}
            <div className="dictionary-editor-footer">
              {!editor.id && <Button type="button" className="dictionary-bulk-link" variant="ghost" color="gray" disabled={busy} onClick={() => openEditor(editor.kind === 'bulk' ? 'single' : 'bulk')}>{editor.kind === 'bulk' ? '单个添加' : '批量添加'}</Button>}
              <div className="dictionary-actions"><Button type="button" variant="soft" color="gray" disabled={busy} onClick={closeEditor}>取消</Button><Button className="sm-tactile" type="submit" loading={busy} disabled={!available || !editor.text.trim()}>{editor.conflict ? '核对后重试' : editor.kind === 'bulk' ? '添加词条' : editor.id ? '保存词条' : '添加词汇'}</Button></div>
            </div>
          </form>
        </>}
      </Dialog.Content>
    </Dialog.Root>

    <AlertDialog.Root open={Boolean(deleteIntent)} onOpenChange={open => {if (!open) closeDelete();}}>
      <AlertDialog.Content className="dictionary-delete-dialog" maxWidth="420px" onOpenAutoFocus={event => {event.preventDefault(); focusAfterRender(() => keepButton.current);}} onCloseAutoFocus={event => event.preventDefault()} onEscapeKeyDown={event => {if (busy) event.preventDefault();}}>
        <AlertDialog.Title>删除这个词条？</AlertDialog.Title>
        <AlertDialog.Description className="dictionary-delete-description">“{deleteIntent?.entry.term}”将不再用于下一次识别，已有口述不受影响。{deleteIntent?.conflict && '词库已更新，请核对当前词条。'}</AlertDialog.Description>
        {readFailure}
        {actionError && <p className="dictionary-error" role="alert">{actionError}</p>}
        <div className="dictionary-actions"><Button ref={keepButton} variant="soft" color="gray" disabled={busy} onClick={closeDelete}>保留</Button><Button color="red" variant="soft" loading={busy} onClick={() => void remove()}>{deleteIntent?.conflict ? '核对后删除' : '删除词条'}</Button></div>
      </AlertDialog.Content>
    </AlertDialog.Root>
  </div>;
}
