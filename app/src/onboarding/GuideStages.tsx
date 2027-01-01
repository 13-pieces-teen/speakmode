import {useState} from 'react';
import {CheckCircledIcon, CheckIcon, CursorTextIcon, KeyboardIcon} from '@radix-ui/react-icons';
import {MacPermissions} from '../components/MacPermissions';
import {VoiceMark} from '../components/VoiceMark';
import {ModeIcon} from '../components/ui';
import {builtinModes, type BuiltinModeOption} from '../modes';
import {examples} from '../modeExamples';
import {shortcutLabel} from '../preferences';

export function Keycap({value}:{value:string}) {
  return <kbd className="ob-keycap">{shortcutLabel(value)}</kbd>;
}

export function WelcomeStage() {
  const [selected, setSelected] = useState(builtinModes[0]);
  const sample = examples[1];
  const outputs: Partial<Record<BuiltinModeOption['id'], string>> = sample.outputs;
  return <div className="ob-welcome-stage">
    <div className="ob-card-heading"><VoiceMark/>一句话，四种写法<span className="ob-badge">本地示例</span></div>
    <div className="ob-demo">
      <p className="ob-speech">{sample.input}</p>
      <div className="ob-demo-options" role="group" aria-label="切换示例写法">
        {builtinModes.map(mode => <button key={mode.id} type="button" aria-pressed={selected.id === mode.id}
          onClick={() => setSelected(mode)}><ModeIcon mode={mode.id}/>{mode.name}</button>)}
      </div>
      <div className="ob-demo-result" aria-live="polite" aria-atomic="true">
        <strong><ModeIcon mode={selected.id}/>{selected.name}</strong>
        <p>{outputs[selected.id]}</p>
      </div>
    </div>
  </div>;
}

export function ShortcutStage({shortcut, tested, capturing}:{shortcut:string; tested:boolean; capturing:boolean}) {
  return <div className="ob-shortcut-stage">
    <div className="ob-card-heading"><KeyboardIcon/>录音快捷键<span className="ob-badge">仅测试按键</span></div>
    <MacPermissions/>
    <div className="ob-keyboard" aria-hidden="true">
      {[6,5].map(count => <div key={count} className="ob-key-row">
        {Array.from({length:count},(_,i) => <span key={i}/>)}
      </div>)}
      <div className={'ob-large-key' + (tested && !capturing ? ' ob-key-tested' : '')}><Keycap value={shortcut}/>{tested && !capturing && <CheckIcon/>}</div>
    </div>
    <p className="ob-key-status" role="status">{capturing ? '正在更改快捷键' : tested ? <><CheckCircledIcon/>快捷键测试通过</> : <><KeyboardIcon/>请按下 {shortcutLabel(shortcut)}</>}</p>
    <p className="ob-card-footnote">{capturing ? '保存后再按一次新快捷键进行测试。' : tested ? '下一步，按同一个键开始口述。' : '现在按键不会启动麦克风。'}</p>
  </div>;
}

export function FinishStage({direct, shortcut, extra}:{direct:boolean;shortcut:string;extra:boolean}) {
  return <div className="ob-finish-stage">
    <div className="ob-finish-mark"><CheckIcon/></div>
    <h2>{extra ? '两次练习已完成' : '口述练习已完成'}</h2>
    <p className="ob-finish-key">按 <Keycap value={shortcut}/> 开始，再按一次结束</p>
    <div className="ob-delivery-note"><CursorTextIcon/><div>
      <strong>{direct ? '直接输入' : '先预览'}</strong>
      <p>{direct ? '成稿后尝试写入光标所在的位置。若没能写入，可以回到首页复制。' : '成稿后在首页核对文字，点击复制，再粘贴到需要的地方。'}</p>
    </div></div>
    <p className="ob-card-footnote">可在「设置」中更改输入方式或再次打开引导。</p>
  </div>;
}
