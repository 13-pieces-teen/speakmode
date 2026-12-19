import { CopyIcon, ReloadIcon } from '@radix-ui/react-icons';
import { Button } from '@radix-ui/themes';
import type { ResolvedMode } from '../model';
import type { BuiltinModeOption } from '../modes';
import { examples } from '../modeExamples';

function PaperPlane() {
  return <svg viewBox="0 0 108 70" className="mode-paper-plane" fill="none" aria-hidden="true">
    <path d="M3 47c30 19 42 1 34-3-7-4-15 12-2 16 9 3 19-1 25-7" stroke="#80a3ff" strokeWidth="1.5" strokeLinecap="round"  />
    <path d="M27 26 98 6 73 59 56 43 48 52l-1-17Z" fill="#4273e7" opacity=".13" transform="translate(0 5)" />
    <path d="M24 24 98 5 47 35Z" fill="white" stroke="#d4e1ff" />
    <path d="m47 35 51-30-49 47Z" fill="#7da0ff" />
    <path d="m49 52 5-14 11 4Z" fill="#194dcc" />
    <path d="m54 38 44-33-24 53Z" fill="#326bff" />
    <path d="m54 38 44-33-27 42Z" fill="#467aff" />
  </svg>;
}

export function ModeExample({ mode, alternate, onSwitch, onAdapt, disabled }: {
  mode: BuiltinModeOption;
  alternate: boolean;
  onSwitch: () => void;
  onAdapt: (sample: string) => void;
  disabled: boolean;
}) {
  const example = examples[alternate ? 1 : 0];
  const outputs: Partial<Record<BuiltinModeOption['id'], string>> = example.outputs;
  return <section id="mode-example" className="mode-example mode-illustrated" aria-label="指令预览">
    <header>
      <span>本地示例</span>
      <Button variant="ghost" size="1" onClick={onSwitch}><ReloadIcon />换个示例</Button>
    </header>
    <div className="mode-example-source">
      <span>口述原文</span>
      <p>{example.input}</p>
    </div>
    <div aria-live="polite" aria-atomic="true">
      <div className="mode-example-output">
        <h3>{mode.name}</h3>
        <p>{outputs[mode.id]}</p>
      </div>
      <p className="mode-example-detail">{mode.detail}</p>
    </div>
    <footer>
      <Button id="mode-adapt" variant="ghost" size="1" disabled={disabled}
        onClick={() => onAdapt(example.input)}><CopyIcon />以此新建</Button>
    </footer>
  </section>;
}

export function LayoutExample({ base }: { base: ResolvedMode }) {
  return <section className="mode-layout-example mode-illustrated" aria-label="排版示例">
    <PaperPlane />
    <h3>排版示例</h3>
    <p className="mode-layout-caption">仅展示组织方式，实际效果请试用</p>
    <div className="mode-example-output" aria-live="polite">
      <p>{base === '轻整理'
        ? '登录页开发已完成，手机端还需测试。邮件提醒暂缓发送，等待确认。'
        : '1. 登录页开发已完成，手机端还需测试。\n2. 邮件提醒暂缓发送，等待确认。'}</p>
    </div>
  </section>;
}
