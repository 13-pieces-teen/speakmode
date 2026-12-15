export interface ActivityDay { date: string; count: number }

// Use UTC only for arithmetic on the ledger's local calendar dates. Days with
// daylight-saving changes are adjacent even if they are not 24 hours apart.
const dayMs = 86_400_000;
export function localDay(now = new Date()) {
  return Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()) / dayMs;
}

export function summarizeActivity(days: ActivityDay[], today: number) {
  const counts = new Map<number, number>();
  let longest = 0;
  let consecutive = 0;
  let last = -Infinity;
  // usage.activity returns one row per active date, in ascending date order.
  for (const { date, count } of days) {
    const day = Date.parse(date) / dayMs;
    if (!Number.isInteger(day) || day > today || count <= 0) continue;
    consecutive = day === last + 1 ? consecutive + 1 : 1;
    longest = Math.max(longest, consecutive);
    counts.set(day, count);
    last = day;
  }
  // An unfinished day does not break a streak that was active yesterday.
  const current = last >= today - 1 ? consecutive : 0;
  return { counts, current, longest };
}

const sunday = (day: number) => day - new Date(day * dayMs).getUTCDay();
const months = '一 二 三 四 五 六 七 八 九 十 十一 十二'.split(' ');

export function activityWindow(today: number, first: number, weeks: number, offset: number) {
  const latest = sunday(today) - (weeks - 1) * 7;
  const maxOffset = Math.max(0, (latest - sunday(first)) / 7);
  const back = Math.min(offset, maxOffset);
  const start = latest - back * 7;
  const end = Math.min(today, start + weeks * 7 - 1);
  const ticks = [];
  // Leave room for the right chevron. Skip a very short first month rather
  // than hiding the label of the complete month that follows it.
  for (let column = 0; column < weeks - 1; column++) {
    const date = new Date((start + column * 7) * dayMs);
    if (date.getUTCDate() <= 7 || (column === 0 && date.getUTCDate() <= 14)) {
      ticks.push({ column, label: months[date.getUTCMonth()] + '月' });
    }
  }
  return { start, end, back, maxOffset, ticks };
}

const weekdays = '日一二三四五六';
export function activityDayLabel(day: number, count: number) {
  const date = new Date(day * dayMs);
  return `${date.getUTCFullYear()}年${date.getUTCMonth() + 1}月${date.getUTCDate()}日 周${weekdays[date.getUTCDay()]} · 口述 ${count} 次`;
}
