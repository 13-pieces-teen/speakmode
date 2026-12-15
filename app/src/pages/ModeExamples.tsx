import { ReloadIcon } from '@radix-ui/react-icons';
import { Button } from '@radix-ui/themes';
import type { ResolvedMode } from '../model';
import type { BuiltinModeOption } from '../modes';

// Static examples let people compare the same input without saving a setting or sending a request.
const examples = [
  {
    input: '嗯，登录 API 已经接好了。麻烦周五前测一下，哦对，先测安卓，再测 iOS。',
    outputs: {
      自动: '登录 API 已接好。麻烦周五前测一下，先测安卓，再测 iOS。',
      聊天消息: '登录 API 接好啦，麻烦周五前测一下。先测安卓，再测 iOS。',
      文档写作: '登录 API 已完成对接。请在周五前完成测试，测试顺序为安卓、iOS。',
      邮件沟通: '登录 API 已完成对接。\n\n烦请在周五前完成测试，先测试安卓，再测试 iOS。',
      技术沟通: '登录 API 已完成对接。请在周五前按以下顺序测试。\n1. 安卓\n2. iOS',
      轻整理: '登录 API 已经接好了。麻烦周五前测一下，先测安卓，再测 iOS。',
      结构: '登录 API 已完成对接。\n请在周五前完成以下测试。\n1. 安卓\n2. iOS',
    },
  },
  {
    input: '那个，新版先别发，缓存的问题还没解决。等修好了先跑回归，通过了再上线。',
    outputs: {
      自动: '新版先别发，缓存问题还没解决。修好后先跑回归，通过后再上线。',
      聊天消息: '新版先别发，缓存问题还没解决。修好后先跑回归，过了再上线。',
      文档写作: '缓存问题尚未解决，暂缓发布新版本。修复后需先完成回归测试，测试通过后再上线。',
      邮件沟通: '缓存问题尚未解决，请暂缓发布新版本。\n\n修复后请先进行回归测试，通过后再上线。',
      技术沟通: '缓存问题尚未解决，暂缓发布。\n1. 修复缓存问题。\n2. 执行回归测试，通过后再上线。',
      轻整理: '新版先别发，缓存问题还没解决。等修好后先跑回归，通过后再上线。',
      结构: '暂缓发布新版。\n1. 修复缓存问题。\n2. 回归测试通过后再上线。',
    },
  },
];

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

export function ModeExample({ mode, alternate, onSwitch }: {
  mode: BuiltinModeOption;
  alternate: boolean;
  onSwitch: () => void;
}) {
  const example = examples[alternate ? 1 : 0];
  return <section id="mode-example" className="mode-example mode-illustrated" aria-label="场合预览">
    <PaperPlane />
    <div aria-live="polite" aria-atomic="true">
      <h3>{mode.id}示例</h3>
      <p className="mode-example-detail">{mode.detail}</p>
      <div className="mode-example-source">
        <span>口述原文</span>
        <p>{example.input}</p>
      </div>
      <div className="mode-example-output">
        <span>整理后</span>
        <p>{example.outputs[mode.id]}</p>
      </div>
    </div>
    <footer>
      <span>本地示例</span>
      <Button variant="ghost" size="1" onClick={onSwitch}><ReloadIcon />换个示例</Button>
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
