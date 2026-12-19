import type { ReactNode } from 'react';
import { GearIcon, HomeIcon, CounterClockwiseClockIcon, MixerHorizontalIcon, ReaderIcon, PersonIcon } from '@radix-ui/react-icons';
import { Button } from '@radix-ui/themes';
import { useDesktop } from '../services/DesktopProvider';
import { recorderPresentation } from '../services/recorderPresentation';
import { WindowChrome } from './WindowChrome';
import { MicrophoneIcon } from './VoiceMark';
import './AppShell.css';

const destinations = [
  ['home', '首页', HomeIcon],
  ['history', '历史记录', CounterClockwiseClockIcon],
  ['modes', '快捷指令', MixerHorizontalIcon],
  ['dictionary', '词典', ReaderIcon],
  ['personalization', '个性化', PersonIcon],
  ['settings', '设置', GearIcon],
] as const;

export type View = typeof destinations[number][0];

interface AppShellProps {
  view: View;
  onNavigate: (view: View) => void;
  onRecorder: () => void;
  starting: boolean;
  children: ReactNode;
}

export function AppShell({ view, onNavigate, onRecorder, starting, children }: AppShellProps) {
  const { available, session, provider, status } = useDesktop();
  const active = session && (session.workerReleased === false ||
    !['idle', 'ready', 'cancelled', 'failed', 'incomplete'].includes(session.state.toLowerCase()) ||
    ['prepared', 'dispatched'].includes(session.deliveryState ?? ''));
  const showSetup = available && status === 'ready' && !provider.configured && !active && !starting;
  const label = active ? recorderPresentation(session).label : starting ? '正在启动' : showSetup ? '配置云端服务' : '开始口述';
  const connection = !available ? '浏览器预览' : status !== 'ready' ? '桌面服务未连接' : !provider.configured ? '云端服务未配置' : '云端服务已配置';

  return <div className="desktop-frame">
    <WindowChrome available={available} />
    <div className="app-shell">
      <aside className="app-sidebar">
        <nav aria-label="主导航" className="main-nav">
          {destinations.map(([id, name, Icon]) => <button key={id} type="button"
            className={id === 'settings' ? 'nav-item settings-nav' : 'nav-item'}
            aria-current={view === id ? 'page' : undefined}
            onClick={() => { if (id !== view || id === 'history') onNavigate(id); }}>
            <Icon aria-hidden="true" />{name}
          </button>)}
        </nav>
        <div className="sidebar-panel">
          <div id="sidebar-connection" className="sidebar-status" role="status"
            data-ready={available && status === 'ready' && provider.configured}>{connection}</div>
          <Button className="sidebar-record" variant="solid" size="2"
            disabled={!available || status !== 'ready' || starting || Boolean(active)}
            title={!available ? '请在桌面应用中开始口述' : label} aria-label={label} aria-describedby="sidebar-connection"
            onClick={onRecorder}>
            {showSetup
              ? <><GearIcon /><span>配置<span className="sidebar-cloud">云端</span>服务</span></>
              : <><MicrophoneIcon /><span>{label}</span></>}
          </Button>
        </div>
      </aside>
      <main className="app-main" key={view} data-view={view} aria-label={destinations.find(([id]) => id === view)?.[1]}>
        {children}
      </main>
    </div>
  </div>;
}
