import { memo, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { ChevronLeftIcon, ChevronRightIcon } from '@radix-ui/react-icons';
import { useDesktop } from '../services/DesktopProvider';
import { activityDayLabel, activityWindow, localDay, summarizeActivity, type ActivityDay } from '../usageActivity';
import './UsageActivity.css';

function useActivity() {
  const { available, command, usage } = useDesktop();
  const [today, setToday] = useState(() => localDay());
  const [days, setDays] = useState<ActivityDay[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    if (!available) return;
    const checkDay = () => {
      if (document.visibilityState === 'visible') setToday(localDay());
    };
    const timer = window.setInterval(checkDay, 30_000);
    window.addEventListener('focus', checkDay);
    document.addEventListener('visibilitychange', checkDay);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('focus', checkDay);
      document.removeEventListener('visibilitychange', checkDay);
    };
  }, [available]);

  useEffect(() => {
    if (!available) return;
    let cancelled = false;
    setFailed(false);
    // Coalesce effects replayed by StrictMode. A stale reply cannot replace
    // the calendar after a new dictation, day rollover or navigation.
    queueMicrotask(async () => {
      if (cancelled) return;
      try {
        const result = await command<{ days: ActivityDay[] }>('usage.activity');
        if (!cancelled) {
          if (!Array.isArray(result?.days)) throw new Error();
          setDays(result.days);
        }
      } catch {
        if (!cancelled) setFailed(true);
      }
    });
    return () => { cancelled = true; };
  }, [available, command, today, usage.date, usage.count, retry]);
  return { available, today, days, failed, reload: () => setRetry(index => index + 1) };
}

const levels = [1, 3, 6, 10];

type ActivityProps = { onHistory: (date: string) => void };
const Calendar = memo(function Calendar({ today, counts, available, onHistory }: ActivityProps & { today: number; counts: Map<number, number>; available: boolean }) {
  const id = useId();
  const grid = useRef<HTMLDivElement>(null);
  const [weeks, setWeeks] = useState(35);
  const [offset, setOffset] = useState(0);
  const [focused, setFocused] = useState<number | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  useLayoutEffect(() => {
    const element = grid.current!;
    const resize = () => setWeeks(Math.max(10, Math.round(element.clientWidth / 21.4)));
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const first = counts.keys().next().value ?? today;
  const { start, end, back, maxOffset, ticks } = activityWindow(today, first, weeks, offset);
  const current = focused === null ? end : Math.max(start, Math.min(focused, end));
  const selected = hover ?? (focused !== null ? current : null);
  const describe = (day: number) => activityDayLabel(day, counts.get(day) ?? 0);
  const open = (day: number) => onHistory(new Date(day * 86_400_000).toISOString().slice(0, 10));
  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Enter' && !event.repeat && counts.has(current)) {
      event.preventDefault();
      open(current);
      return;
    }
    const moves: Record<string, number> = {
      ArrowLeft: current - 7, ArrowRight: current + 7,
      ArrowUp: current - 1, ArrowDown: current + 1, Home: start, End: end,
    };
    if (!(event.key in moves) || event.ctrlKey || event.altKey || event.metaKey) return;
    event.preventDefault();
    setHover(null);
    setFocused(Math.max(start, Math.min(moves[event.key], end)));
  }
  return <>
    <div className="activity-body" inert={!available}>
      <div className="activity-days" aria-hidden="true">
        {Array.from('SMTWTFS', (day, i) => <span key={i}>{day}</span>)}
      </div>
      <div className="activity-grid" role="grid" tabIndex={0} aria-label="每天的口述次数" ref={grid}
        aria-activedescendant={`${id}-${current}`}
        onKeyDown={onKeyDown} onBlur={() => setFocused(null)} onFocus={() => setFocused(current)}
        onPointerLeave={() => setHover(null)}>
        {Array.from({ length: 7 }, (_, row) => <div role="row" key={row}>
          {Array.from({ length: weeks }, (_, column) => {
            const day = start + column * 7 + row;
            if (!available || day > today) return <span key={column} aria-hidden="true" className="activity-future" onPointerEnter={() => setHover(null)} />;
            const count = counts.get(day) ?? 0;
            return <span key={column} id={`${id}-${day}`} role="gridcell" aria-label={describe(day)}
              data-level={levels.filter(limit => count >= limit).length}
              data-current={day === selected || undefined}
              onPointerEnter={() => setHover(day)}
              title={count ? describe(day) + '，查看当天记录' : undefined}
              onClick={() => {
                if (count) open(day);
                else { grid.current?.focus({ preventScroll: true }); setFocused(day); }
              }} />;
          })}
        </div>)}
      </div>
    </div>
    <div className="activity-axis">
      <button type="button" aria-label="查看较早的口述活动" disabled={back >= maxOffset}
        onClick={() => setOffset(Math.min(maxOffset, back + 4))}><ChevronLeftIcon /></button>
      <div aria-hidden="true">{ticks.map(tick => <span key={tick.column}
        style={{ left: `min(${tick.column / weeks * 100}%, 100% - 54px)` }}>{tick.label}</span>)}</div>
      <button type="button" aria-label="查看较新的口述活动" disabled={back === 0}
        onClick={() => setOffset(Math.max(0, back - 4))}><ChevronRightIcon /></button>
    </div>
    <div className="activity-foot">
      <div className="activity-legend" title="每天口述 1–2 次、3–5 次、6–9 次、10 次及以上">
        更少{levels.map((level, index) => <i key={level} data-level={index + 1} />)}更多
      </div>
      {!available ? <span>在桌面应用中查看口述日历</span> : selected !== null ?
        <span>{describe(selected)}{counts.has(selected) && (hover !== null ? ' · 查看记录 ↗' : ' · 回车查看')}</span> :
        <span>{counts.size ? '点击蓝色方格查看当天记录' : '首次口述后，这里会显示每天的口述次数'}</span>}
    </div>
  </>;
});

export function UsageActivity({ onHistory }: ActivityProps) {
  const { available, today, days, failed, reload } = useActivity();
  const { counts, current, longest } = useMemo(() => summarizeActivity(days ?? [], today), [days, today]);
  const loading = available && !days && !failed;
  return <section className="usage-activity" aria-label="累计口述活动" aria-busy={loading}>
    {failed ? <p className="activity-notice" role="status">暂时无法读取口述日历
        <button type="button" onClick={reload}>重新读取</button>
      </p> : <>
        <dl className="activity-totals">
          <div><dt>活跃天数</dt><dd>{days ? counts.size : '—'}<span>天</span></dd></div>
          <div title="今天还未口述时，连续天数统计到昨天"><dt>当前连续天数</dt><dd>{days ? current : '—'}<span>天</span></dd></div>
          <div><dt>最长连续天数</dt><dd>{days ? longest : '—'}<span>天</span></dd></div>
        </dl>
        {loading ? <p className="activity-loading" role="status">正在读取口述日历…</p> :
          <Calendar today={today} counts={counts} available={available} onHistory={onHistory} />}
      </>}
  </section>;
}
