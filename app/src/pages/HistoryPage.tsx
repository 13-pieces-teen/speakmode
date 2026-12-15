import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { Button, IconButton, Spinner, TextField } from '@radix-ui/themes';
import { ArrowRightIcon, Cross2Icon, MagnifyingGlassIcon, ReaderIcon } from '@radix-ui/react-icons';
import { ModeIcon, PageHeading } from '../components/ui';
import { HistoryListItem } from '../components/HistoryListItem';
import { HistoryDetail } from '../components/HistoryDetail';
import { useDesktop } from '../services/DesktopProvider';
import { errorMessage } from '../services/bridge';
import { useNavigationGuard } from '../components/NavigationGuard';
import { fromDetail, modeLabel, type Dictation } from '../model';
import { clearDeletedPersonalizationReferences } from '../services/personalizationReferences';
import './history.css';

interface HistoryPageProps {
  selectedId: string | null;
  onSelect: (id: string | null) => void;
}

// Arrow navigation previews the list summary without requesting the complete history body.
function HistoryPreview({ record, onOpen }: { record: Dictation; onOpen: (id: string) => void }) {
  return <section className="history-preview surface" aria-label="口述预览">
    <header className="history-preview-header">
      <span className="history-preview-mode"><ModeIcon mode={record.mode} />{modeLabel(record)}</span>
      <time>{record.group} {record.time}</time>
    </header>
    <h2 className="history-preview-title">口述预览</h2>
    <p className="history-preview-text">{record.current.join('\n').trim() || record.title}</p>
    <footer>
      <div className="history-key-hints">
        <span><kbd>↑</kbd><kbd>↓</kbd> 浏览</span>
        <span><kbd>Enter</kbd> 打开</span>
      </div>
      <Button onClick={() => onOpen(record.id)}>打开记录<ArrowRightIcon /></Button>
    </footer>
  </section>;
}

export function HistoryPage({ selectedId, onSelect }: HistoryPageProps) {
  const desktop = useDesktop();
  const navigation = useNavigationGuard();
  const [query, setQuery] = useState(desktop.query);
  const [listError, setListError] = useState('');
  const [searching, setSearching] = useState(false);
  const [previewId, setPreviewId] = useState<string | null>(null);
  const [fetched, setFetched] = useState<Dictation | null>(null);
  const [detailError, setDetailError] = useState('');
  const [retry, setRetry] = useState(0);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const detailRef = useRef<HTMLDivElement>(null);
  const searchRun = useRef(0);
  const selectedButton = useRef<HTMLButtonElement>(null);
  const loadRef = useRef(desktop.loadRecord);
  loadRef.current = desktop.loadRecord;
  useEffect(() => () => { searchRun.current++; }, []);

  // An edit can move the selected item out of a search or a reloaded page.
  // Keep the most recently displayed detail, never an earlier read of that ID.
  const listed = desktop.records.find(record => record.id === selectedId);
  useEffect(() => {
    if (!selectedId) setFetched(null);
    else if (listed?.detail) setFetched(listed);
  }, [selectedId, listed]);
  const fallback = fetched?.id === selectedId && (!listed ||
    (listed.revision === fetched.revision && listed.sourceRevisionId === fetched.sourceRevisionId)) ? fetched : listed;
  const selected = clearDeletedPersonalizationReferences(
    listed?.detail ? listed : desktop.temporaryResult?.session.id === selectedId
      ? fromDetail(desktop.temporaryResult, true) : fallback,
    desktop.personalizationReferences
  );

  useEffect(() => {
    setDetailError('');
    if (!selectedId || selected?.detail) return;
    let active = true;
    void loadRef.current(selectedId).then(record => {
      if (active) setFetched(record);
    }).catch(error => {
      if (active) setDetailError(errorMessage(error));
    });
    return () => { active = false; };
  }, [selectedId, selected?.detail, retry]);

  const grouped = useMemo(() => {
    const groups = new Map<string, Dictation[]>();
    for (const record of desktop.records) {
      const entries = groups.get(record.group);
      if (entries) entries.push(record);
      else groups.set(record.group, [record]);
    }
    return groups;
  }, [desktop.records]);

  const selectRecord = useCallback((id: string) => {
    navigation.request(() => onSelect(id));
  }, [navigation.request, onSelect]);
  const focusDetail = useCallback(() => {
    // Returning to the open record must preserve its draft without asking to leave.
    detailRef.current?.querySelector<HTMLElement>('h2')?.focus();
  }, []);

  function backToList() {
    // The list is hidden in a small window until the detail is unmounted.
    const previous = selectedButton.current;
    setPreviewId(selectedId);
    onSelect(null);
    requestAnimationFrame(() => {
      const target = previous?.isConnected ? previous : searchRef.current;
      target?.focus({ preventScroll: true });
      target?.scrollIntoView({ block: 'nearest' });
    });
  }

  useEffect(() => {
    function find(event: globalThis.KeyboardEvent) {
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'f' ||
        event.defaultPrevented || event.isComposing || !searchRef.current ||
        document.querySelector('[role="dialog"], [role="alertdialog"], [role="listbox"]')) return;
      event.preventDefault();
      const focus = () => {
        searchRef.current?.focus();
        searchRef.current?.select();
      };
      if (searchRef.current.getClientRects().length) focus();
      else navigation.request(() => {
        onSelect(null);
        requestAnimationFrame(focus);
      });
    }
    document.addEventListener('keydown', find);
    return () => document.removeEventListener('keydown', find);
  }, [navigation.request, onSelect]);

  function search(value: string) {
    navigation.request(() => {
      const run = ++searchRun.current;
      onSelect(null);
      setQuery(value);
      setPreviewId(null);
      setListError('');
      setSearching(true);
      listRef.current?.scrollTo(0, 0);
      void desktop.searchHistory(value).catch(error => {
        if (run === searchRun.current) setListError(errorMessage(error));
      }).finally(() => {
        if (run === searchRun.current) setSearching(false);
      });
    });
  }
  function loadMore() {
    const run = searchRun.current;
    setListError('');
    void desktop.loadMore().catch(error => {
      if (run === searchRun.current) setListError(errorMessage(error));
    });
  }
  function clear() {
    search('');
    searchRef.current?.focus();
  }

  function onListKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.nativeEvent.isComposing || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
    const input = event.target === searchRef.current;
    if (input && event.key === 'Escape' && query) {
      event.preventDefault();
      clear();
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Enter'].includes(event.key) || desktop.historyLoading || searching) return;
    const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>('.history-record-button');
    if (!buttons?.length) return;
    if (event.key === 'Enter') {
      if (input) {
        event.preventDefault();
        buttons[0].click();
      }
      return;
    }
    const index = Array.from(buttons).findIndex(button => button === event.target);
    if (!input && index < 0) return;
    event.preventDefault();
    if (event.key === 'ArrowDown') buttons[index + 1]?.focus();
    else if (index === 0) searchRef.current?.focus();
    else buttons[input ? buttons.length - 1 : index - 1]?.focus();
  }

  const keyword = query.trim();
  const loading = desktop.historyLoading || searching;
  const empty = !grouped.size || Boolean(listError && desktop.nextCursor === null);
  const preview = desktop.records.find(record => record.id === previewId) ?? desktop.records[0];
  return <div className="history-page page-stack" data-view={selectedId ? 'detail' : 'list'}>
    <PageHeading title="历史记录" description="查找口述、修改成稿，或对照识别原文。"/>
    <div className="history-layout sm-dotted" data-empty={empty && !selectedId}>
      <section className="history-index surface" aria-label="口述记录" onKeyDown={onListKeyDown}>
        <div className="history-index-heading">
          <h2 className="section-title">{keyword ? '搜索结果' : '口述记录'}</h2>
          <span className="history-count" role="status">{loading ? '正在读取…' : listError ? '' : `${desktop.historyTotal} 条`}</span>
        </div>
        <TextField.Root ref={searchRef} size="2" type="search" placeholder="搜索口述记录" aria-label="搜索口述记录"
          aria-keyshortcuts="Control+f" value={query} onFocus={() => setPreviewId(null)} onChange={e => search(e.target.value)} className="history-search">
          <TextField.Slot><MagnifyingGlassIcon/></TextField.Slot>
          {loading && <TextField.Slot side="right"><Spinner aria-label="正在更新口述记录"/></TextField.Slot>}
          {query ? <TextField.Slot side="right">
            <IconButton size="1" variant="ghost" color="gray" aria-label="清空搜索" onClick={clear}><Cross2Icon/></IconButton>
          </TextField.Slot> : !loading && <TextField.Slot side="right"><kbd aria-hidden="true">Ctrl + F</kbd></TextField.Slot>}
        </TextField.Root>
        <div ref={listRef} className="history-list-scroll" aria-busy={loading}>
          <div className="history-record-groups" inert={searching && !empty}>
            {empty ? <div className="history-list-empty" role="status">
              {loading ? <Spinner size="3"/> : keyword ? <MagnifyingGlassIcon/> : <ReaderIcon/>}
              <h3>{loading ? '正在读取记录' : listError ? '未能读取记录' : keyword ? '没有找到这段口述' : '还没有口述记录'}</h3>
              {!loading && (listError ? <p className="inline-error" role="alert">{listError}</p>
                : <p>{keyword ? '试试更短的关键词，或清空搜索查看全部记录。'
                  : desktop.available ? '开启保留历史后，完成的口述会出现在这里。' : '在桌面应用中完成口述后，记录会出现在这里。'}</p>)}
              {!loading && listError && <Button variant="soft" size="2" onClick={() => search(query)}>重试</Button>}
              {!loading && !listError && keyword && <Button variant="soft" size="2" onClick={clear}>查看全部记录</Button>}
            </div> : [...grouped].map(([group, entries]) =>
              <section className="history-date-group" key={group} aria-label={group}>
                <h3 className="history-date-label">{group}</h3>
                <ul className="history-record-list">
                  {entries.map(record => <li key={record.id} onFocus={() => setPreviewId(record.id)}>
                    <HistoryListItem record={record} selected={record.id === selectedId}
                      previewed={!selectedId && preview?.id === record.id}
                      onSelect={record.id === selectedId ? focusDetail : selectRecord}
                      keyword={searching ? '' : keyword} buttonRef={record.id === selectedId ? selectedButton : undefined}/>
                  </li>)}
                </ul>
              </section>)}
          </div>
          {!empty && desktop.nextCursor !== null && <div>
            {listError && <p role="alert" className="inline-error">{listError}</p>}
            <Button className="history-load-more" variant="soft" color="gray" loading={loading} onClick={loadMore}>
              {listError ? '重新载入' : '载入更多'}
            </Button>
          </div>}
        </div>
      </section>
      {(!empty || selectedId) && <div className="history-detail-shell" ref={detailRef}>
        {selected?.detail ? <HistoryDetail key={selected.id} record={selected} onBack={backToList}/> :
          selectedId ? <section className="history-unselected surface">
            {detailError ? <ReaderIcon/> : <Spinner size="3"/>}
            <h2 aria-live="polite" tabIndex={-1}>{detailError ? '无法读取此记录' : '正在读取完整内容'}</h2>
            {detailError && <p className="inline-error" role="alert">{detailError}</p>}
            <div className="history-retry-actions">
              <Button variant="soft" color="gray" onClick={backToList}>返回列表</Button>
              {detailError && <Button onClick={() => setRetry(value => value + 1)}>重试</Button>}
            </div>
          </section> : searching ? <section className="history-unselected surface" role="status">
            <Spinner size="3"/>正在读取记录
          </section> : preview && <HistoryPreview record={preview} onOpen={selectRecord}/>}
      </div>}
    </div>
  </div>;
}
