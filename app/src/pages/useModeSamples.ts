import { useEffect, useState } from 'react';
import { fromSummary, type Dictation } from '../model';
import type { HistoryPage } from '../services/contracts';
import { useDesktop } from '../services/DesktopProvider';

/** The editor can use recent summaries without opening a record on the history page. */
export function useModeSamples(id: string | null, details: Dictation[]) {
  const { records, recordsQuery, recordsFiltered, available, command, loadRecord } = useDesktop();
  const filtered = Boolean(recordsQuery || recordsFiltered);
  const [recent, setRecent] = useState<Dictation[]>([]);
  const [selected, setSelected] = useState<Dictation>();
  const [listError, setListError] = useState(false);
  const [readError, setReadError] = useState(false);
  const [retry, setRetry] = useState(0);

  // Only fetch a separate page when history's current search hides recent items.
  useEffect(() => {
    setListError(false);
    if (!available || !filtered) { setRecent([]); return; }
    let current = true;
    void command<HistoryPage>('history.list', { query: '', cursor: null, limit: 20 })
      .then(page => { if (current) setRecent(page.items.map(fromSummary)); })
      .catch(() => { if (current) { setRecent([]); setListError(true); } });
    return () => { current = false; };
  }, [filtered, records, command, available, retry]);

  const choices = filtered ? recent : records.slice(0, 20);
  const item = id ? choices.find(record => record.id === id) : undefined;
  const cached = item && details.find(record => record.id === id && record.sourceRevisionId === item.sourceRevisionId);
  const pendingId = cached ? undefined : item?.id;
  const revision = item?.sourceRevisionId;
  useEffect(() => {
    setReadError(false);
    setSelected(undefined);
    if (!pendingId) return;
    let current = true;
    void loadRecord(pendingId)
      .then(record => {
        if (!current) return;
        if (record.sourceRevisionId === revision) setSelected(record);
        else setReadError(true);
      })
      .catch(() => { if (current) setReadError(true); });
    return () => { current = false; };
  }, [pendingId, revision, loadRecord, retry]);

  const sample = cached ?? (item && selected?.id === item.id && selected.sourceRevisionId === revision ? selected : undefined);
  return {
    choices, sample, loading: Boolean(item && !sample && !readError),
    error: listError ? '未能读取最近口述。' : item && readError ? '未能读取识别稿。' : '',
    reload: () => setRetry(previous => previous + 1),
  };
}
