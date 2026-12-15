import { Button, Popover } from '@radix-ui/themes';
import { ChevronDownIcon, ExclamationTriangleIcon, ArrowRightIcon } from '@radix-ui/react-icons';
import { useDesktop } from '../services/DesktopProvider';
import { MicrophoneIcon } from './VoiceMark';
import { languageLabels, type Preferences } from '../preferences';
import './InputPreferences.css';

export function InputPreferences({ preferences, onSettings }: { preferences: Preferences; onSettings: () => void }) {
  const { devices, devicesStatus } = useDesktop();
  const device = devices.find(item => item.id === preferences.microphoneId);
  const missing = devicesStatus === 'ready' && (preferences.microphoneId
    ? !device || device.available === false : !devices.some(item => item.available !== false));
  const warning = devicesStatus === 'error' ? '设备读取失败' : missing ? '麦克风不可用' : '';
  const microphone = preferences.microphoneId ? device?.name ?? '所选设备' : '系统默认';
  const language = languageLabels[preferences.language];
  return <Popover.Root>
    <Popover.Trigger>
    <button type="button" className="input-preferences" data-warning={Boolean(warning)}
      aria-label={`输入偏好：${warning || microphone}，${language}`} title={`${microphone} · ${language}`}>
      {warning ? <ExclamationTriangleIcon aria-hidden="true" /> : <MicrophoneIcon />}
      <span className="input-summary"><span className="preference-label">输入偏好</span><span>{warning || microphone} · {language}</span></span>
      <ChevronDownIcon className="input-chevron" aria-hidden="true" />
    </button>
    </Popover.Trigger>
    <Popover.Content className="input-preferences-body" aria-label="输入偏好" sideOffset={6} align="start">
      <dl><div><dt>麦克风</dt><dd>{microphone}</dd></div><div><dt>识别语言</dt><dd>{language}</dd></div></dl>
      <Popover.Close><Button variant="soft" size="2" onClick={onSettings}>修改输入设置<ArrowRightIcon aria-hidden="true" /></Button></Popover.Close>
    </Popover.Content>
  </Popover.Root>;
}
