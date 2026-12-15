import { useId, useState } from 'react';
import { Button, Checkbox, Select } from '@radix-ui/themes';
import { CheckIcon, MixerHorizontalIcon, UpdateIcon } from '@radix-ui/react-icons';
import type { AppWritingScene } from '../appWriting';
import {
  defaultStyle,
  sceneNames,
  scenes,
  styleOptions,
  templates,
  type PersonalizationConfig,
  type PersonalizationStyle,
} from '../services/personalization';

export type StyleScope = 'global' | AppWritingScene;
const sentenceChoices = [
  ['default', '按场合决定', [24, 15, 20]],
  ['concise', '更紧凑', [19, 12]],
  ['complete', '完整句子', [24, 24, 18]],
] as const;
const options = {
  keepEnglishTerms: '保留口述中的 API、backend 等术语',
  fewerCourtesies: '不额外添加寒暄和结束语',
  paragraphs: '转换话题时另起一段',
  lists: '只在你明确列举时使用列表',
};
const presets = [
  { name: '简短消息', value: { ...defaultStyle, sentenceStyle: 'concise', fewerCourtesies: true } },
  {
    name: '正式汇报',
    value: { ...defaultStyle, tone: 'formal', sentenceStyle: 'complete', paragraphs: true, lists: true },
  },
  {
    name: '技术笔记',
    value: { ...defaultStyle, keepEnglishTerms: true, paragraphs: true, lists: true, fewerCourtesies: true },
  },
  { name: '恢复默认写法', value: defaultStyle },
] satisfies { name: string; value: PersonalizationStyle }[];

export function StyleEditor({
  config,
  scope,
  onScope,
  value,
  onChange,
  onRemove,
}: {
  config: PersonalizationConfig;
  scope: StyleScope;
  onScope: (next: StyleScope) => void;
  value: PersonalizationStyle | undefined;
  onChange: (style: PersonalizationStyle) => void;
  onRemove: () => void;
}) {
  const profile = config.profiles.find((item) => item.id === config.activeProfileId);
  const suggestion = templates.find((item) => item.profession && item.profession === profile?.profession);
  const suggestionLabels = Object.entries(suggestion?.suggestion ?? {})
    .map(([key, setting]) => {
      if (key === 'sentenceStyle') return setting === 'concise' ? '更紧凑' : '完整句子';
      if (key === 'tone') return '正式语气';
      return styleOptions.find((option) => option.key === key)?.label;
    })
    .join('、');
  return (
    <div className="writing-style">
      <div className="writing-scope">
        <Select.Root value={scope} onValueChange={(next) => onScope(next as StyleScope)}>
          <Select.Trigger aria-label="表达习惯适用范围" variant="ghost" />
          <Select.Content>
            <Select.Item value="global">通用表达习惯</Select.Item>
            {scenes.map((scene) => (
              <Select.Item key={scene} value={scene}>
                {sceneNames[scene]}场合覆盖
              </Select.Item>
            ))}
          </Select.Content>
        </Select.Root>
        {value && (
          <Select.Root value="" onValueChange={(index) => onChange({ ...presets[Number(index)].value })}>
            <span className="writing-presets">
              <MixerHorizontalIcon aria-hidden="true" />
              <Select.Trigger aria-label="套用写作风格" variant="ghost" placeholder="套用风格" />
            </span>
            <Select.Content>
              {presets.map((item, i) => (
                <Select.Item key={item.name} value={String(i)}>
                  {item.name}
                </Select.Item>
              ))}
            </Select.Content>
          </Select.Root>
        )}
      </div>
      {scope === 'global' && config.sceneOverrides.length > 0 && (
        <div className="style-overrides">
          已单独设置
          {config.sceneOverrides.map((item) => (
            <button key={item.scene} type="button" onClick={() => onScope(item.scene)}>
              {sceneNames[item.scene]}
            </button>
          ))}
        </div>
      )}
      {scope !== 'global' && (
        <div className="writing-override">
          <span>
            {value
              ? '本场合独立使用下方整套习惯，通用习惯的改动不会同步。'
              : '目前沿用通用习惯。单独设置会先复制当前通用习惯。'}
          </span>
          {value ? (
            <Button variant="soft" onClick={onRemove}>
              恢复通用习惯
            </Button>
          ) : (
            <Button variant="soft" onClick={() => onChange({ ...config.preferences })}>
              为{sceneNames[scope]}单独设置
            </Button>
          )}
        </div>
      )}
      {value && (
        <>
          <fieldset className="sentence-picker">
            <legend>句子写法</legend>
            <div>
              {sentenceChoices.map(([id, label, widths]) => (
                <label key={id} data-selected={value.sentenceStyle === id}>
                  <input
                    type="radio"
                    name="personalization-sentence"
                    checked={value.sentenceStyle === id}
                    value={id}
                    onChange={() => onChange({ ...value, sentenceStyle: id })}
                  />
                  <span className="sentence-lines" aria-hidden="true">
                    {widths.map((width, i) => (
                      <i key={i} style={{ width }} />
                    ))}
                  </span>
                  {label}
                  {value.sentenceStyle === id && <CheckIcon aria-hidden="true" />}
                </label>
              ))}
            </div>
          </fieldset>
          <div className="writing-tone">
            <strong>表达语气</strong>
            <div role="group" aria-label="表达语气">
              {(['natural', 'formal'] as const).map((tone) => (
                <button
                  type="button"
                  key={tone}
                  aria-pressed={value.tone === tone}
                  onClick={() => onChange({ ...value, tone })}
                >
                  {tone === 'natural' ? '自然' : '正式'}
                </button>
              ))}
            </div>
          </div>
          <div className="writing-rules">
            {styleOptions.map((option) => (
              <label key={option.key} title={option.help}>
                <span>
                  <strong>{option.label}</strong>
                  <small>{options[option.key]}</small>
                </span>
                <Checkbox
                  aria-label={option.label}
                  checked={value[option.key]}
                  onCheckedChange={(checked) => onChange({ ...value, [option.key]: checked === true })}
                />
              </label>
            ))}
          </div>
          {suggestion && (
            <div className="writing-suggestion">
              <div>
                <strong>{suggestion.name}建议</strong>
                <span>{suggestionLabels}</span>
              </div>
              <Button
                size="1"
                variant="soft"
                aria-label="将建议加入当前草稿"
                onClick={() => onChange({ ...value, ...suggestion.suggestion })}
              >
                采用建议
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
}

// These are curated examples. Personal information and trial input never enter this function.
function example(style: PersonalizationStyle, alternate: boolean) {
  const formal = style.tone === 'formal',
    brief = style.sentenceStyle === 'concise',
    full = style.sentenceStyle === 'complete';
  const term = style.keepEnglishTerms ? (alternate ? 'Demo' : 'API') : alternate ? '演示' : '接口';
  const greeting = style.fewerCourtesies ? '' : formal ? '各位好，' : '大家好，';
  const start = alternate
    ? formal
      ? '请提前准备以下两项材料。'
      : '会前要准备两样东西。'
    : formal
      ? '以下是两项工作进展。'
      : '同步两项进展。';
  const items = alternate
    ? [
        brief ? '新版设计稿' : full ? '请带上最新版本的设计稿。' : '带上新版设计稿。',
        brief ? '可运行的' + term : full ? '请提前准备好可运行的' + term + '。' : '准备一份可运行的' + term + '。',
      ]
    : [
        brief ? '登录页已完成。' : full ? '登录页面的开发工作已经完成。' : '登录页已经完成了。',
        brief
          ? term + ' 联调预计周五完成。'
          : full
            ? term + ' 的联调工作仍在进行，预计周五完成。'
            : term + ' 还在联调，预计周五完成。',
      ];
  const end = alternate
    ? formal
      ? '会议定于周三下午三点开始。'
      : '周三下午三点开会。'
    : formal
      ? '上线前请再做一轮回归测试。'
      : '上线前再跑一轮回归测试。';
  const list = style.lists
    ? '\n' + items.map((s) => '• ' + s).join('\n')
    : items.map((s) => (/[。]$/.test(s) ? s : s + '。')).join('');
  const separator = style.paragraphs ? '\n\n' : style.lists ? '\n' : '';
  return (greeting + start + list + separator + end).replace(/接口 |演示 /gu, (s) => s.trim());
}

function InkPen() {
  const id = useId();
  return (
    <svg className="writing-pen" width="136" height="91" viewBox="0 0 136 91" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id={id} x1="0" y1="0" x2="0" y2="1" gradientUnits="objectBoundingBox">
          <stop stopColor="#252a35" />
          <stop offset=".18" stopColor="#626b78" />
          <stop offset=".45" stopColor="#292d37" />
          <stop offset="1" stopColor="#0d1019" />
        </linearGradient>
      </defs>
      <path
        d="M3 73c13-5 43-32 41-24C42 58 9 84 14 85c10 0 36-27 32-21-4 8-13 17 1 10 5-2 10-3 16-4"
        stroke="#3161fa"
        strokeWidth="2.4"
        strokeLinecap="round"
      />
      <g transform="translate(62 70) rotate(-48)">
        <path d="M0 0l20-7 7 7-7 7L0 0Z" fill="#f9fbff" stroke="#8f9ab3" strokeWidth="1" />
        <path d="M0 0h21l-1 7Z" fill="#aab6cd" />
        <path d="M0 0h13" stroke="#101422" strokeWidth="1.2" />
        <circle cx="12" r="1.7" fill="#202635" />
        <rect x="19" y="-8.5" width="63" height="17" rx="6" fill={`url(#${id})`} />
        <path d="M22-8.5v17M36-8.5v17M39-8.5v17" stroke="#b5bfcd" strokeWidth="1.5" />
        <path d="M51-6.5h25" stroke="#e7edfc" strokeWidth="2" strokeLinecap="round" />
      </g>
    </svg>
  );
}

export function WritingPreview({ style, scope }: { style: PersonalizationStyle; scope: StyleScope }) {
  const [alternate, setAlternate] = useState(false);
  return (
    <section className="writing-preview" aria-label="本地写法示例">
      <InkPen />
      <h2>写法预览</h2>
      <p>{scope === 'global' ? '通用' : sceneNames[scope]}习惯 · 本地示例</p>
      <div className="writing-page" aria-live="polite" aria-atomic="true">
        {example(style, alternate)}
      </div>
      <button type="button" onClick={() => setAlternate((value) => !value)}>
        <UpdateIcon aria-hidden="true" />
        换个示例
      </button>
    </section>
  );
}
