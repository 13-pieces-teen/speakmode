# SpeakMode 开发指南

当前桌面源码版本为 **0.3.1**，前端 package 版本为 **0.4.35**。历史记录筛选、个性化预览和设置搜索见 [0.3.1 发布说明](releases/v0.3.1.md)。新版界面、口述活动日历和录音浮条见 [0.3.0 发布说明](releases/v0.3.0.md)。长语音字幕、弱网恢复和中文事实校验见 [0.2.50 发布说明](releases/v0.2.50.md)。中文数字和跨识别分片的处理见 [0.2.49 发布说明](releases/v0.2.49.md)。应用内更新见 [0.2.48 发布说明](releases/v0.2.48.md)。自动整理的时间预算、失败提示和候选核对入口见 [0.2.47 发布说明](releases/v0.2.47.md)。快捷键行为见[快速双按取消](experiments/hotkey-quick-cancel-2026-11-15.md)和[短按唤起](experiments/hotkey-short-press-2026-11-15.md)。

F8 等普通触发键按下即响应，单独修饰键仍按完整手势处理；所有快捷键共用的开始/结束及 500ms 快速连按取消规则保留。[0.2.43 快捷键切换记录](experiments/hotkey-toggle-2026-11-14.md)中的释放时序仅用于历史对照。

## 环境准备

支持目标为 Windows x64，需要：

- Node.js 22.12+ 与 npm。
- 支持 edition 2024 的 Rust MSVC 工具链。
- Microsoft C++ Build Tools 与 Windows SDK。
- WebView2 Runtime。

仓库不包含个人配置、API Key、历史数据库、录音、安装包或本机工具链。第三方打包材料随仓库提供；保留 `app/` 与 `docs/third-party/nsis-resources/` 的相对布局。

## 本地运行

```powershell
git clone https://github.com/13-pieces-teen/speakmode.git
cd speakmode/app
npm ci
npm run check
npm run build
npm run tauri -- dev --target x86_64-pc-windows-msvc
```

在应用 **设置 → 云端服务** 配置自己的服务、模型与 Key。新配置默认使用 `qwen3-asr-flash-realtime` 识别和 `qwen3.8-flash` 整理，可分别切换。具体可用性取决于账号、地域与供应商。

只预览前端时，可在 `app/` 运行 `npm run dev`。普通浏览器预览展示界面，不生成示例数据，也不执行原生录音、快捷键或跨应用输入。

日常开发与桌面检查应复用同一份绝对路径的 `CARGO_TARGET_DIR`，不要按版本复制编译缓存。详见[构建与缓存管理](build-cache.md)。

## 检查与打包

从仓库根目录运行前端类型检查、全部 `scripts/*-check.mjs` 合成测试与生产构建。

```powershell
npm --prefix app run check
npm --prefix app test
npm --prefix app run build
```

构建后可运行 Python 工具测试与隔离浏览器检查。后者需要 Python Playwright 和 Microsoft Edge，会从本地 `app/dist/` 加载资源，检查首页与录音浮层的首次加载、页面导航、字体回退和键盘操作。

```powershell
python -X utf8 -m unittest discover -s scripts -p 'test_*.py'
python -X utf8 scripts/window-loading-browser-qa.py
```

项目随附已生成的界面字体子集。更新常用文案后可按[性能优化与验证记录](experiments/optimization-2026-12-15.md)重新生成。日常构建不依赖字体工具。

实时字幕、弱网重试、中文数值校验和历史检索对照见[实时听写优化报告](experiments/live-dictation-2026-12-15.md)。中文钟点校验及恢复面板的独立浏览器回归步骤见[语音输入与失败恢复优化](experiments/dictation-recovery-2026-12-15.md)。

从仓库根目录运行 Windows 桌面检查、库测试和安装包构建：

```powershell
.\scripts\build-desktop.ps1 -Task Check -ValidateOnly
.\scripts\build-desktop.ps1 -Task Check
.\scripts\build-desktop.ps1 -Task Test
.\scripts\build-desktop.ps1 -Task Package
```

统一脚本使用 `x86_64-pc-windows-msvc` 和锁定依赖，在构建前后检查缓存与磁盘余量。打包调用本地 Tauri CLI，生成 Windows NSIS 安装包；不会启动应用或安装器。

合成 helper 不打开麦克风或请求云模型。Rust 测试使用项目专用 `.test-data/`；被忽略的 maintenance child 测试由父测试在受控目录启动。源码检查、真实口述、宿主输入与安装升级分别验收，具体记录见[验证文档](validation.md)。

## 代码导航

| 路径 | 内容 |
| --- | --- |
| `app/src/` | React 页面、组件、typed bridge、来源对照与录音浮层 |
| `app/src-tauri/src/engine/` | 会话状态、取消、指令选择、整理与一次性输入协调 |
| `app/src-tauri/src/platform/` | WASAPI 采音、重采样、全局快捷键与 UIA/Win32 输入 |
| `app/src-tauri/src/cloud/` | 供应商目录、ASR 协议、整理适配与系统凭据 |
| `app/src-tauri/src/core/` | SQLite worker、持久化、版本恢复与提交仲裁 |
| `app/src-tauri/windows/` | Windows NSIS 模板与维护 hooks |
| `docs/` | 产品、开发、验证与第三方材料 |
| `scripts/` | 构建入口与隔离验证工具 |

## README 图片

当前界面截图从生产构建生成，固定示例数据仅由隔离浏览器 bridge 注入：

```powershell
npm --prefix app run build
python scripts/capture-readme-assets.py
```

该工具需要已有的 Python Playwright 和 Microsoft Edge；截图输出至 `docs/assets/readme/`，采集收据写入被忽略的 `.validation/readme-assets/`。制作与素材分类见[README 素材说明](readme-assets.md)。
