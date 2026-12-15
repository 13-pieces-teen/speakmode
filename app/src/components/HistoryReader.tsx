import { Fragment, useEffect, useMemo, useRef, useState } from 'react';
import { IconButton } from '@radix-ui/themes';
import { ChevronDownIcon, ChevronUpIcon } from '@radix-ui/react-icons';

type Match = { start: number; end: number };
const fold = (text: string) => text.normalize('NFKC').toLowerCase().replace(/ß/g, 'ss').replace(/ς/g, 'σ');

// Keep offsets in the original string. Full-width letters and ligatures can
// change length during normalization, but copy and edit must keep the original.
export function findMatches(text: string, keyword: string, limit = Infinity): Match[] {
  if (!keyword || !text) return [];
  const needle = fold(keyword);
  let haystack = fold(text);
  const offsets: number[] = [];
  if (haystack.length !== text.length || /[\u0300-\u036f]/u.test(text)) {
    haystack = '';
    for (const { segment, index } of new Intl.Segmenter().segment(text)) {
      const part = fold(segment);
      haystack += part;
      for (let i = 0; i < part.length; i++) offsets.push(index);
    }
    offsets.push(text.length);
  }
  const hits: Match[] = [];
  let at = 0;
  while (needle && hits.length < limit && (at = haystack.indexOf(needle, at)) !== -1) {
    const start = offsets[at] ?? at;
    at += needle.length;
    while (at < offsets.length - 1 && offsets[at] === offsets[at - 1]) at++;
    hits.push({ start, end: offsets[at] ?? at });
  }
  return hits;
}

export function highlightExcerpt(text: string, keyword: string) {
  const hit = findMatches(text, keyword, 1)[0];
  if (!hit) return { hit: false, content: text.slice(0, 1200) };
  const before = Array.from(text.slice(Math.max(0, hit.start - 60), hit.start)).slice(-30).join('');
  return { hit: true, content: <>{hit.start > before.length && '…'}{before}<mark>{text.slice(hit.start, hit.end)}</mark>{text.slice(hit.end, hit.end + 1200)}</> };
}

export function HistoryReader({ text, keyword, other, showOther }: {
  text: string; keyword: string; other: string; showOther?: () => void;
}) {
  const hits = useMemo(() => findMatches(text, keyword), [text, keyword]);
  const [index, setIndex] = useState(0);
  const active = useRef<HTMLElement>(null);
  const position = index < hits.length ? index : 0;
  useEffect(() => {
    const element = active.current;
    if (!element) return;
    const frame = requestAnimationFrame(() => element.scrollIntoView({ block: 'nearest', behavior: 'instant' }));
    return () => cancelAnimationFrame(frame);
  }, [position, text, keyword]);
  // Bound DOM nodes for a one-character query in a very long transcript.
  const start = hits.length > 300 ? position : 0;
  const excerpts = hits.length > 300 ? hits.slice(position, position + 1) : hits;
  return <>
    <div className="history-hit-nav">
      <span role="status">{hits.length ? `匹配 ${position + 1} / ${hits.length}` : '本稿未找到匹配文字'}</span>
      {hits.length > 1 && <>
        <IconButton variant="ghost" size="1" aria-label="上一处匹配" onClick={() => setIndex((position + hits.length - 1) % hits.length)}><ChevronUpIcon /></IconButton>
        <IconButton variant="ghost" size="1" aria-label="下一处匹配" onClick={() => setIndex((position + 1) % hits.length)}><ChevronDownIcon /></IconButton>
      </>}
      {showOther && <button type="button" onClick={showOther}>查看{other}中的匹配</button>}
    </div>
    <div className="record-text"><p>
      {excerpts.map((hit, i) => <Fragment key={hit.start}>
        {text.slice(excerpts[i - 1]?.end ?? 0, hit.start)}
        <mark data-active={i + start === position} ref={i + start === position ? active : undefined}>{text.slice(hit.start, hit.end)}</mark>
      </Fragment>)}
      {text.slice(excerpts.at(-1)?.end ?? 0)}
    </p></div>
  </>;
}
