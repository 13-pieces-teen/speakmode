import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import ts from '../app/node_modules/typescript/lib/typescript.js';

const source = await readFile(new URL('../app/src/usageActivity.ts', import.meta.url), 'utf8');
const { outputText } = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
});
const { localDay, summarizeActivity, activityDayLabel, activityWindow } =
  await import('data:text/javascript;base64,' + Buffer.from(outputText).toString('base64'));

const day = date => Date.parse(date) / 86_400_000;
const rows = dates => dates.map(date => ({ date, count: 3 }));

test('The calendar uses local date parts, independently of UTC offsets and leap days', () => {
  const today = localDay(new Date(2024, 2, 1, 0, 1));
  assert.equal(today, day('2024-03-01'));
  assert.equal(activityDayLabel(today - 1, 3), '2024年2月29日 周四 · 口述 3 次');
  const leap = summarizeActivity(rows(['2024-02-28', '2024-02-29', '2024-03-01']), today);
  assert.equal(leap.current, 3);
  assert.equal(leap.longest, 3);
});

test('A streak survives an unfinished day, but not a complete day without usage', () => {
  const entries = rows(['2025-12-30', '2025-12-31', '2026-01-01', '2026-01-04', '2026-01-05']);
  const today = day('2026-01-06');
  const { counts, current, longest } = summarizeActivity(entries, today);
  assert.equal(counts.size, 5);
  assert.equal(counts.get(today - 1), 3);
  assert.equal(current, 2);
  assert.equal(longest, 3);
  assert.equal(summarizeActivity(entries, today + 1).current, 0);
});

test('An empty ledger and future dates add no active days', () => {
  const today = day('2026-12-15');
  const empty = { counts: new Map(), current: 0, longest: 0 };
  assert.deepEqual(summarizeActivity([], today), empty);
  assert.deepEqual(summarizeActivity(rows(['2026-12-16']), today), empty);
  assert.equal(activityWindow(today, today, 34, 4).back, 0);
});

test('The current view ends today. Older views run Sunday to Saturday and stop at the first active week', () => {
  const today = day('2026-12-15'), first = day('2025-07-23');
  for (const weeks of [12, 28, 34, 44]) {
    const latest = activityWindow(today, first, weeks, 0);
    assert.equal(latest.end, today);
    const earlier = activityWindow(today, first, weeks, 4);
    assert.equal(latest.start - earlier.start, 28);
    assert.equal(earlier.end - earlier.start, weeks * 7 - 1);
    assert.ok(earlier.ticks.every(tick => tick.column >= 0 && tick.column < weeks - 1));
    const oldest = activityWindow(today, first, weeks, 500);
    assert.equal(oldest.start, day('2025-07-20'));
    assert.equal(oldest.back, oldest.maxOffset);
  }
});
