<p align="center">
  <img src="docs/assets/readme/hero.webp" alt="SpeakMode — 说得自然，写得清楚。Windows 语音输入与文字整理。" width="1000" />
</p>

<p align="center">
  <strong>按一下右 Alt，把自然口述变成可直接使用的文字。</strong><br />
  日常口述自动整理，需要时再改写成清单、邮件或给 AI 的任务。
</p>

<p align="center">
  <img src="docs/assets/readme/status.svg" alt="当前桌面源码 v0.3.1 · Windows x64 · 自备 API Key · Tauri 2、Rust 与 React" width="594" />
</p>

<p align="center">
  <a href="https://github.com/13-pieces-teen/speakmode/releases/latest/download/SpeakMode-windows-x64-setup.exe"><strong>下载 Windows x64 安装包</strong></a> ·
  <a href="https://github.com/13-pieces-teen/speakmode/releases/latest">最新版本与更新说明</a><br />
  <a href="#demo">流程演示</a> ·
  <a href="#features">核心优势</a> ·
  <a href="#screenshots">界面一览</a> ·
  <a href="#start">开始使用</a> ·
  <a href="docs/development.md">开发指南</a>
</p>

<a id="demo"></a>

## 从开口到成稿，三步完成

**开始录音 → 录音整理 → 输入文本框**

在要输入的位置按下 <kbd>右 Alt</kbd>，自然地说话；再按一次结束，SpeakMode 整理后尝试自动输入。录音中可以停顿、查资料，也可以调整光标位置。

<p align="center">
  <img src="docs/assets/readme/workflow.gif" alt="SpeakMode 流程示意：开始录音，整理口述，最后把整段成稿粘贴到邮件正文文本框" width="960" />
</p>

<p align="center"><sub>12 秒循环流程示意，使用示例文案与自定义快捷键；默认快捷键为右 Alt，当前界面见下方截图。</sub></p>

<a id="features"></a>

## 为什么用 SpeakMode

| 开口就能写，需要时再改 | 原话留得住，改动看得见 |
| --- | --- |
| 清理口头语和重复，结合口述与应用偏好自然成稿。常用格式可以保存成自己的快捷指令。 | 保留识别稿与成稿，按需查看差异、恢复选定内容；本地修改支持撤销。 |
| **常用词和表达，由你决定** | **识别与整理，服务自由搭配** |
| 项目名、人名、英文缩写可加入个人词典；在成稿中纠词后，可选择记住这个写法。表达习惯与职业画像按需开启。 | 语音识别与文字整理分别配置供应商、模型和 Key，支持自定义 OpenAI 兼容整理服务。 |

### 同一句话，整理成适合使用的文字

> **口述示例**<br />
> 嗯，大家好，那个周五下午三点开评审会。请大家提前把演示材料发给我。如果会议室还没确认的话，先别发邀请。

**邮件成稿示例**

> 大家好：
>
> 周五下午三点召开评审会，请大家提前将演示材料发给我。
>
> 如果会议室尚未确认，请先不要发送邀请。

<sub>示例用于说明整理目标；实际结果取决于识别内容、所选模型与规则。</sub>

### 让成稿适应你的日常工作

以下快捷指令功能和截图对应当前开发版。已发布安装包包含的功能以各版本发布说明为准。

- **智能整理**默认开启。常规口述可以直接开始，升级会保留已选的默认写法。
- **快捷改写**支持「列成清单」「写成邮件」「给 AI 的任务」和自定义指令。生成 AI 任务时只整理要求，不会把内容提交给另一个 Agent 执行。
- **指令快捷键**可在「设置 → 录音与输入」按需绑定 Ctrl + Shift + F1 至 F8，每条指令可绑定一个组合键。按一次开始，再按一次结束。组合键也可能被前台应用接收，请避开冲突。
- **成稿语言独立选择**：跟随口述，或整理为英文成稿。
- **个人词典**：手工维护、批量添加、纠词记忆，也可导入本机已缓存的 Typeless 词表。
- **可选个性化**：从简短消息、正式汇报或技术笔记开始调整写法。可按场合设置专用习惯，选择哪些场合会参考工作背景。
- **紧凑录音浮条**：显示麦克风音量和处理进度。在设置中开启实时字幕后，可以展开回看，按 Esc 返回实时字幕。
- **保留可用结果**：整理异常先尝试兜底自动整理；只有完整整理通过后才保存成稿并尝试输入。仍未完成时保留识别稿供重试。

<a id="screenshots"></a>

## 界面一览

首页优先显示最近成稿。点击下方指令可以打开这条记录并预选改写方式，确认生成时才调用文字服务。口述日历按日期显示使用次数，还能查看活跃天数和连续使用天数。

<p align="center">
  <a href="docs/assets/readme/home.png"><img src="docs/assets/readme/home.png" alt="SpeakMode 首页展示最近一次成稿、快捷改写和输入偏好" width="1000" /></a>
</p>

<table>
  <tr>
    <td width="50%" align="center"><a href="docs/assets/readme/scenes.png"><img src="docs/assets/readme/scenes.png" alt="快捷指令库与同一句口述的改写示例" width="490" /></a><br /><strong>挑选和自定义指令</strong><br /><sub>对比同一句口述的不同结果，从示例创建常用格式。</sub></td>
    <td width="50%" align="center"><a href="docs/assets/readme/dictionary.png"><img src="docs/assets/readme/dictionary.png" alt="个人词典：项目名、技术术语和英文缩写词卡，支持搜索与添加" width="490" /></a><br /><strong>常用专名，自己掌握</strong><br /><sub>把常用写法加入词典，供后续录音参考。</sub></td>
  </tr>
</table>

<details>
<summary><strong>展开更多界面：原稿对照、个性化与服务配置</strong></summary>

### 找回原话，也能局部恢复

点击首页日历的蓝色方格，直接查看当天保存的口述。在历史记录中，可以组合日期、指令和关键词查找记录，直接从预览复制全文。如果关键词只出现在识别稿里，打开记录会直接定位到原话。

历史详情中的改写以识别稿为基础，生成预览会调用文字服务，可能产生费用。保存后只更新该条本地记录，可撤销，已输入其他应用的文字保持不变。

成稿和识别稿可以分别查看、复制，也可以并排核对。选定识别稿中的文字和成稿里的目标位置，就能只恢复需要的部分。

![识别稿与成稿的对照及局部恢复界面](docs/assets/readme/history.png)

### 让表达更符合你的习惯

调整句子长短、语气和分段时，本地示例会立即变化。保存设置后，主动选择对比试写，文字服务会用同一段原文分别生成基础版和个性化版。两版结果并排展示，差异会高亮标出。试写可能产生服务费用。

![个性化界面中的表达习惯、本地写法预览与对比试写](docs/assets/readme/personalization.png)

### 两个阶段，分别选择服务

语音识别可选阿里云百炼或 Google；文字整理可选阿里云百炼、DeepSeek、Kimi、智谱、OpenAI 或自定义兼容服务。

![云端服务配置界面：识别与整理分别配置，并展开整理供应商列表](docs/assets/readme/providers.png)

</details>

<sub>截图来自当前生产前端，使用固定示例数据；点击图片可查看原图。[素材来源与制作说明](docs/readme-assets.md)。</sub>

<a id="start"></a>

## 开始使用

### macOS（源码预览）

见 [macOS 构建与验收](docs/macos.md)。Mac 默认按右 Option 开始和结束录音，在设置中可改为组合键。请先允许麦克风和辅助功能，密钥保存在登录钥匙串。请勿安装 Windows 版本；当前 macOS 预览版需要手动更新。

### Windows

从 [GitHub Releases 下载最新 Windows x64 安装包](https://github.com/13-pieces-teen/speakmode/releases/latest/download/SpeakMode-windows-x64-setup.exe)，安装后即可使用，无需配置开发环境。实际口述需要自备云服务 API Key。

**当前开发版**的首次使用引导支持在本地切换四种写法，查看同一句话的整理效果。完成一次「智能整理」练习即可结束引导，也可再试「列成清单」。

安装包目前未做 Windows 代码签名，系统可能显示发布者未知或 SmartScreen 提示。首次安装需要联网准备 WebView2 Runtime。支持应用内更新的版本可在「设置 → 应用更新」检查、下载和安装签名更新。旧版本可下载最新版安装包覆盖升级。各版本的更新说明、验证范围与 SHA256 校验文件见 [Release 页面](https://github.com/13-pieces-teen/speakmode/releases/latest)。

### 运行桌面应用

准备 Node.js **22.12+**、npm、支持 edition 2024 的 Rust MSVC 工具链、Microsoft C++ Build Tools / Windows SDK，以及 WebView2 Runtime。

```powershell
git clone --branch main --single-branch https://github.com/13-pieces-teen/speakmode.git
cd speakmode/app
npm ci
npm run tauri -- dev --target x86_64-pc-windows-msvc
```

### 配置一次，然后开口

1. 打开 **设置 → 云端服务**，分别选择语音识别与文字整理服务，保存对应的模型和 API Key。
2. 把光标放到要输入的文本框。
3. 按 <kbd>右 Alt</kbd> 开始，再按一次结束；核对文本框中的结果。需要调整时，到历史记录查看、纠词或复制。

供应商的账号权限、地域、模型可用性和费用以你自己的服务配置为准。Google 识别使用录音结束后转写的方式，单次上限为 7 分钟。

### 数据与控制

- API Key 在 Windows 保存在 **Windows Credential Manager**，在 Mac 保存在 **登录钥匙串**，由原生后端读取。
- 音频发送到你选择的识别服务；识别文字与整理规则发送到你选择的文字整理服务。
- 历史记录在本地管理，可关闭历史保存。个人词典会用于对应识别请求。
- 输入位置感知与职业画像可选开启；启用后，相关参考内容按设置提供给整理服务。
- 自动输入前会复核目标；目标改变或无法确认可写位置时保留结果，供你手动复制。

SpeakMode 持续开发中。识别与整理结果仍需按任务核对，实际应用的输入兼容性也会不同；当前验证范围见[验证记录](docs/validation.md)。

## 开发与参与

界面由 **React 19 + TypeScript + Radix** 构建，**Tauri 2 + Rust** 负责采音、识别、整理、系统输入与本地数据。

| 入口 | 内容 |
| --- | --- |
| [开发指南](docs/development.md) | 运行、检查、测试、打包与代码导航 |
| [构建与缓存管理](docs/build-cache.md) | Windows 构建入口、共享缓存与磁盘预算 |
| [Release 发布流程](docs/releases.md) | 版本标签、自动构建与安装包下载 |
| [首次使用引导](docs/desktop-onboarding.md) | 服务准备、快捷键测试与口述练习 |
| [验证记录](docs/validation.md) | 各项验证的范围与证据 |
| [第三方材料](docs/third-party/README.md) | 第三方代码、资源和许可说明 |

欢迎通过 [Issues](https://github.com/13-pieces-teen/speakmode/issues) 反馈使用问题或提出改进建议。描述使用的指令、实际表现和期望结果，有助于复现与讨论。

---

<sub>第三方代码和资源遵循各自随附许可证。本仓库尚未声明第一方开源许可证。</sub>
