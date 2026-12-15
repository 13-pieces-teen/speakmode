import { useState, type CSSProperties } from 'react';
import { InfoCircledIcon } from '@radix-ui/react-icons';
import { useUsageOverview, type UsagePeriod } from '../hooks/useUsageOverview';
import { UsagePeriodSwitch } from './UsagePeriodSwitch';
import './UsageOverview.css';

const usageNumber = new Intl.NumberFormat('zh-CN');

function numberWidth(...values: string[]): CSSProperties {
  // Fit exact totals, including grouping separators, on a single line.
  const width = [...values.join('')].reduce((sum, char) => sum + (char === '—' ? 1 : char === ',' ? 0.35 : 0.65), 0);
  return { '--usage-number-width': width } as CSSProperties;
}

export function UsageOverview() {
  const [period, setPeriod] = useState<UsagePeriod>('today');
  const usage = useUsageOverview(period);
  const { value } = usage;
  const title = period === 'today' ? '今日概览' : '累计概览';
  const count = value ? usageNumber.format(value.count) : '—';
  const characters = value ? usageNumber.format(value.sourceCharCount) : '—';
  const speed = value && value.captureDurationMs > 0
    ? usageNumber.format(Math.round(value.sourceCharCount * 60000 / value.captureDurationMs)) : '—';
  const seconds = value ? Math.floor(value.captureDurationMs / 1000) : null;
  const hours = seconds !== null && seconds >= 3600;
  const major = seconds === null ? '—' : usageNumber.format(Math.floor(seconds / (hours ? 3600 : 60)));
  const minor = seconds === null ? '—' : String(Math.floor(seconds / (hours ? 60 : 1)) % 60);
  const exact = hours ? `${major} 小时 ${minor} 分 ${seconds % 60} 秒` : undefined;
  const dateLabel = usage.date.replace(/^(\d{4})-(\d{2})-(\d{2})$/, '$1 年 $2 月 $3 日');
  const showStatus = !usage.available || usage.failed || usage.loading || (period === 'today' && value?.count === 0);

  return <section className="usage-overview" aria-label={title} aria-busy={usage.loading}>
    <div className="usage-period">
      <h2>洞察</h2>
      <details className="usage-info">
        <summary aria-label="用量统计说明"><InfoCircledIcon aria-hidden="true" /></summary>
        <p>本机日期为 {dateLabel}。只统计已完成的口述，平均速度为识别字数除以录音分钟数。切换范围时，日历始终显示累计活动。修改或删除历史记录不影响统计。</p>
      </details>
      <p className={`usage-read-status${showStatus ? '' : ' sr-only'}`} role="status">
        {!usage.available ? '桌面端可查看' : usage.failed ? <>
          <span>{value ? '更新失败 · 旧值' : '读取失败'}</span>
          <button type="button" onClick={() => void usage.reload()}>重新读取</button>
        </> : usage.loading ? (value ? '正在更新…' : '正在读取…') :
          period === 'today' && value?.count === 0 ? '今日暂无口述' :
            period === 'today' ? dateLabel : '此设备已完成的口述'}
      </p>
      <UsagePeriodSwitch value={period} onChange={setPeriod} />
    </div>
    <dl className="usage-metrics">
      <div className="usage-metric"><dt>口述字数</dt><dd style={numberWidth(characters)}><strong>{characters}</strong><span>字</span></dd></div>
      <div className="usage-metric"><dt>口述次数</dt><dd style={numberWidth(count)}><strong>{count}</strong><span>次</span></dd></div>
      <div className="usage-metric"><dt>平均口述速度</dt><dd className="usage-speed" style={numberWidth(speed)}><strong>{speed}</strong><span>字/分钟</span></dd></div>
      <div className="usage-metric"><dt>口述时长</dt><dd className="usage-duration" title={exact} aria-label={exact} style={numberWidth(major, minor)}><strong>{major}</strong><span>{hours ? '小时' : '分'}</span><strong>{minor}</strong><span>{hours ? '分钟' : '秒'}</span></dd></div>
    </dl>
  </section>;
}
