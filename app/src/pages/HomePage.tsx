import { Button, DropdownMenu, Kbd } from '@radix-ui/themes';
import { ArrowRightIcon, ChevronDownIcon, ChevronRightIcon, ClockIcon, CursorTextIcon, EyeOpenIcon, ReaderIcon } from '@radix-ui/react-icons';
import type { Dictation, Mode } from '../model';
import { useDesktop } from '../services/DesktopProvider';
import { ModeBadge, ModeIcon } from '../components/ui';
import { LatestDictationPreview } from '../components/LatestDictationPreview';
import { CopyAction } from '../components/CopyAction';
import { HomeSectionCard } from '../components/HomeSectionCard';
import { quickCommands } from '../modes';
import { useModes } from '../hooks/useModes';
import { InputPreferences } from '../components/InputPreferences';
import { UsageOverview } from '../components/UsageOverview';
import { EmptyStateNote } from '../components/EmptyStateNote';
import type { Preferences } from '../preferences';
import { UsageActivity } from '../components/UsageActivity';
import { version } from '../../src-tauri/tauri.conf.json';
import './home.css';

interface HomePageProps {
  preferences: Preferences;
  records: Dictation[];
  onRewrite: (id: string, mode: Mode) => void;
  onOpen: (id: string) => void;
  onDictionary: () => void;
  onHistory: (day?: string) => void;
  onSettings: (section: 'recording' | 'output' | 'provider' | 'updates') => void;
  onManageModes: () => void;
  onPersonalization: () => void;
}

function HomeShortcut({ shortcut, onSettings }: { shortcut: string; onSettings: () => void }) {
  const keys = shortcut.split(/\s*\+\s*/);
  return <button type="button" className="home-shortcut" onClick={onSettings}
    aria-label={`查看录音快捷键设置，当前为 ${shortcut}`} title="按一次开始，再按一次结束。点击修改快捷键">
    <span className="preference-label">口述快捷键</span>
    <span className="home-shortcut-keys">{keys.map((key, index) => <span className="home-shortcut-key-part" key={index}>
      {index > 0 && '+'}<Kbd>{key}</Kbd>
    </span>)}</span>
    <ChevronRightIcon aria-hidden="true" />
  </button>;
}

function RecentDictations({ records, onOpen, onHistory }: Pick<HomePageProps, 'records' | 'onOpen' | 'onHistory'>) {
  if (records.length < 2) return null;
  return <HomeSectionCard className="recent-section" titleId="recent-title" title="更早的口述"
    action={<Button variant="ghost" size="1" onClick={() => onHistory()}>全部记录<ArrowRightIcon /></Button>}>
    {records.slice(1, 3).map(record => <button className="recent-item" key={record.id} onClick={() => onOpen(record.id)}>
      <ModeIcon mode={record.mode} />
      <span className="recent-copy"><strong>{record.title}</strong></span>
      <time>{record.group} {record.time}</time><ChevronRightIcon aria-hidden="true" />
    </button>)}
  </HomeSectionCard>;
}

function EmptyDictation({ preferences, onSettings, onManageModes }: Pick<HomePageProps, 'preferences' | 'onSettings' | 'onManageModes'>) {
  const { available, provider, historyLoading, errors, recordsQuery, recordsFiltered } = useDesktop();
  if (historyLoading) return <p className="home-read-state" role="status">正在读取最近的口述…</p>;
  if (recordsQuery || recordsFiltered || errors.some(e => e.operation === 'history')) return <p className="home-read-state">暂时无法读取最近的口述。</p>;
  const setup = available && !provider.configured;
  return <div className="home-empty">
    <EmptyStateNote />
    <div className="home-empty-copy">
      <strong>{setup ? '连接语音识别与文字整理服务' : '从一句话开始'}</strong>
      <p>{!available ? '在桌面应用中开始口述，成稿会显示在这里。'
        : setup ? '选择服务和模型，保存对应的 API Key 后就能开始口述。'
        : !preferences.keepHistory ? '你已关闭历史保存，新口述仅显示临时结果。'
        : preferences.delivery === 'preview' ? '结束录音后，在这里检查文字，再复制到输入框。'
        : '把光标放在输入框，按快捷键口述。结束后可在这里查看或复制成稿。'}</p>
      {setup ? <Button variant="soft" onClick={() => onSettings('provider')}>前往设置<ArrowRightIcon /></Button>
        : <Button variant="soft" onClick={onManageModes}><ReaderIcon />浏览快捷指令</Button>}
    </div>
  </div>;
}

function LatestCommands({record,onRewrite}: {record: Dictation;onRewrite: HomePageProps['onRewrite']}) {
  const {modes,sessionAvailable}=useModes();
  if (!sessionAvailable || (record.detail && !record.detail.source.complete)) return null;
  return <div className="latest-commands" role="group" aria-label="快捷改写">
    {quickCommands.map(command=><Button key={command.id} variant="surface" size="2"
      onClick={()=>onRewrite(record.id, command.id)}><ModeIcon mode={command.id}/>{command.name}</Button>)}
    {modes.length>0 && <DropdownMenu.Root>
      <DropdownMenu.Trigger><Button variant="ghost" color="gray">我的指令<ChevronDownIcon/></Button></DropdownMenu.Trigger>
      <DropdownMenu.Content className="latest-custom-menu" align="end" aria-label="我的指令">
        {modes.map(mode=><DropdownMenu.Item key={mode.id} onSelect={()=>onRewrite(record.id,mode.id)}>{mode.name}</DropdownMenu.Item>)}
      </DropdownMenu.Content>
    </DropdownMenu.Root>}
  </div>;
}

export function HomePage({ preferences, records, onRewrite, onOpen, onHistory, onSettings, onManageModes, onPersonalization, onDictionary }: HomePageProps) {
  const { dictionary } = useDesktop();
  const latest = records[0];
  const direct = preferences.delivery === 'insert';
  const DeliveryIcon = direct ? CursorTextIcon : EyeOpenIcon;
  const delivery = direct ? '直接插入' : '先预览';
  return <div className="home-page">
    <header className="home-hero"><h1>开口说，不用打字</h1></header>
    <aside className="home-rail" aria-label="口述偏好">
      <div className="home-preferences">
        <HomeShortcut shortcut={preferences.shortcut} onSettings={() => onSettings('recording')} />
        <button type="button" className="home-delivery" onClick={() => onSettings('output')} title="修改成稿交付方式">
          <span className="preference-label">成稿方式</span>
          <span className="home-delivery-value"><DeliveryIcon aria-hidden="true" />{delivery}</span>
          <ChevronRightIcon aria-hidden="true" />
        </button>
      </div>
      <div className="home-device"><InputPreferences preferences={preferences} onSettings={() => onSettings('recording')} /></div>
      <button className="home-writing" type="button" onClick={onPersonalization}>
        <svg className="home-pen" viewBox="0 0 64 40" fill="none" aria-hidden="true">
          <path d="M4 30C13 27 34 8 30 5C25 0 7 33 19 34C28 35 41 13 37 14C33 15 26 36 35 32C40 30 49 20 46 20C41 20 37 35 44 32Q51 28 60 29" stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
        </svg>
        <strong>个性化表达</strong><span>让成稿更像你的写法</span>
        <span className="home-writing-action">调整偏好</span>
      </button>
      <button className="home-lexicon" type="button" onClick={onDictionary}>
        <strong>个人词典<ArrowRightIcon aria-hidden="true" /></strong>
        <span>{dictionary?.entries.length ? `已收录 ${dictionary.entries.length} 个词条` : '添加人名和专业术语'}</span>
      </button>
      <div className="home-version">版本 v{version}<button type="button" onClick={() => onSettings('updates')}>应用更新</button></div>
    </aside>
    <div className="home-insights">
      <HomeSectionCard className="latest-card" titleId="latest-title" title="最近一次口述"
        action={latest ? <time><ClockIcon aria-hidden="true" />{latest.temporary ? '临时结果' : latest.group} {latest.time}</time> : undefined}>
        {latest ? <>
          <div className="latest-metadata"><ModeBadge mode={latest.mode} resolved={latest.resolved} name={latest.modeName}
            sourceState={latest.sourceState} receipt={latest.detail?.output?.writingReceipt} />
            {latest.modified && <span className="modified-label">已修改</span>}
            {latest.previewOnly && <span className="modified-label">仅显示摘要</span>}
          </div>
          <div className="latest-actions"><CopyAction record={latest} label="复制结果">
            <Button variant="ghost" color="gray" onClick={() => onOpen(latest.id)}>查看与调整<ArrowRightIcon /></Button>
          </CopyAction></div>
          <LatestDictationPreview key={`${latest.id}:${latest.revision}`} record={latest} />
          <LatestCommands record={latest} onRewrite={onRewrite}/>
        </> : <EmptyDictation preferences={preferences} onSettings={onSettings} onManageModes={onManageModes} />}
      </HomeSectionCard>
      <UsageOverview />
      <UsageActivity onHistory={onHistory} />
      <RecentDictations records={records} onOpen={onOpen} onHistory={onHistory} />
    </div>
  </div>;
}
