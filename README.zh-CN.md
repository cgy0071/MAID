# MAID · Multi-Agent Inter-harness Dispatch

[English](README.md) | 中文

[秘书管理手册](workbench/src/secretary-guide.zh-CN.md)介绍工作区状态查询、宿主升级与任务投递排查。

[QQ 与微信私聊离线演示](docs/secretary-messaging.zh-CN.md)（仅源码，未接入真实账号）。

**轻量级多项目 AI 终端工作台与项目秘书。**

同时推进多个代码或科研项目时，你不必在十几个终端窗口间来回切换、反复核对每个 AI 改了什么。MAID 提供两种可独立使用、也可组合的形态：

- **Windows 原生终端工作台（推荐先试）**：Rust 编写的单文件 TUI，解压即用，**无需安装 Python、AWO 或 Herdr**，统一管理置顶秘书、多个项目和后台活会话。
- **可选 Python CLI 与 AWO 进阶工作流**：面向需要**知识库只读学习**（[study](docs/study.md)）、**先审草稿再派工**以及**独立审核与证据链**的深度场景，可与兼容引擎 [AWO](https://github.com/cgy0071/agent-workflow-orchestrator) 配合使用。

---

## 一、Windows 原生终端工作台（开箱即用）

### 安装与版本管理

首次安装默认使用**稳定版**。在 Windows x64 的 PowerShell 中运行以下命令，无需管理员权限。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1 | iex"
```

打开新的 PowerShell 或 CMD，输入 `maid` 即可启动。**旧版用户**如果遇到 `install` 或 `update` 命令无法识别，请先重跑上方安装命令一次，再打开新终端。

**更新时仍看到旧的宿主升级提示？** `maid update` 使用本机缓存的管理脚本。在 PowerShell 中运行一次以下命令，仅刷新脚本，保留客户端版本、通道、项目索引和运行中的宿主。自定义安装路径请在命令末尾加上 `-InstallDir 'D:\你的安装目录'`。

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1))) -RefreshManagerOnly
```

| 操作 | 命令 |
|---|---|
| 启动当前版本 | `maid` |
| 更新当前通道，保持稳定版或预览版的选择 | `maid update` |
| 下载并切换到最新预览版 | `maid install preview` |
| 下载并切回最新稳定版 | `maid install stable` |
| 查看当前版本 | `maid --version` |
| 查看程序路径、项目索引和后台宿主状态 | `maid --diagnose` |
| 用隔离的示例项目试用 | `maid --demo` |

**预览版**可提前体验新功能，也可能存在影响日常工作的缺陷。两个通道共用真实项目和会话数据，切回稳定版不会撤销数据变更。只想试用界面时，请运行 `maid --demo`。

`maid update` 只更新当前通道。如果只能找到旧版本，或已安装预览版但发布列表里没有预览版，当前版本会继续生效。要主动切回稳定版，请运行 `maid install stable`。

切换通道后运行 `maid --diagnose`。若显示 `Host: compatible`，可继续使用。若显示 `Update ready`，请参阅[更新后台宿主](#更新后台宿主)。若回退后提示宿主比工作台新，请用 `maid install preview` 切回预览版，等当前工作结束后再降级。

### 便携版与首次使用

如需免安装运行，可从 [GitHub Releases](https://github.com/cgy0071/MAID/releases/latest) 下载 `MAID-<version>-windows-x64.zip`。上表的 `install` 和 `update` 命令由安装器生成的 `maid.cmd` 提供，便携版需手动下载新版。

1. **完整解压**压缩包后，直接双击 `maid.exe` 启动（命令行下可用 `maid.exe --demo` 进入隔离示例，`maid.exe --pty-smoke` 做本地终端自检）。
2. 新建对话选择 **Local Shell** 即可零门槛体验；本机已安装 Codex CLI、Claude Code 或 Antigravity CLI 时可直接选用。
3. 详细说明见 [Windows 入门指南](docs/windows-workbench.zh-CN.md)，也可从本仓库 [Rust 源码](workbench/) 自行构建。

用 `maid --diagnose` 查看当前程序、项目索引和宿主，或用 `maid --clients` 对比历史恢复、消息接收与宿主交接能力。开发者可查看[内置适配器说明](docs/harness-adapters.zh-CN.md)。首页按 `/` 搜索项目、客户端或角色，`Alt+I` 查看待办，`Alt+J` 查看近期任务，Tab 切换视图。在 Resume 页按 `/` 搜索当前项目的历史对话标题。

### 窗口自查与重启

安装时可通过 `-InstallSkill` 选装 [MAID Skill](skills/maid-workbench/SKILL.md)。在托管窗口内向 `maid bridge` 传入 `{"op":"window_context"}`，或使用同名 MCP 工具读取本窗口角色、任务和交接备注。客户端响应 Ctrl+C 退出后，界面显示 CLIENT EXITED。点击 Restart 恢复已绑定对话，或点击 New chat 开始新对话并保留角色、任务和交接备注。按 R 执行当前显示的操作。需要命令行时选 Use Shell（若可用），完成工作后输入 `exit` 再重启。Close 会移除窗口。

### 让秘书检查工作区

按 S 设置秘书，选择可执行命令的 AI 客户端，然后问“哪些项目有任务积压？哪些窗口正在等回执？”秘书可只读查询当前宿主管理的窗口、角色、活动状态和输入权占用。查询结果不含聊天正文。普通窗口改名为秘书不会获得权限。

```mermaid
flowchart LR
    A[置顶秘书] -->|只读查询| B[当前宿主]
    B --> C[排队中] --> E[Alt+J 检查投递]
    B --> D[已投递] --> F[Alt+I 核对回执]
```

升级后，若安装器提示宿主兼容，可保留现有对话。若秘书查不到状态，先核对宿主是否已更新。离线手册可运行 `maid --secretary-guide` 查看。

### 更新后台宿主

安装后，在 MAID 外新开 PowerShell，运行 `maid --diagnose`。若宿主兼容，可继续工作。若提示待更新，先保存草稿、完成任务并按 `Ctrl+]` 释放输入权，再运行 `maid --upgrade-host --check` 只读预检。

- **Ready** 表示客户端空闲且历史已核实。全部就绪后，运行 `maid --upgrade-host` 并核对恢复的对话。
- **Wait** 后会列出该窗口的阻塞原因。若缺少历史编号，退出前先到 Resume 核对记录。若客户端仍在工作，等它完成后再检查。
- **预览版 rc.7** 增加 Grok 恢复支持。若运行中的宿主提示可用 `maid --upgrade-host --stage-ready`，可选择先退出就绪客户端。请保留这些窗口条目。它们会暂时不可用，处理剩余阻塞并运行 `maid --upgrade-host` 后才会恢复。当前宿主若为 rc.6，需先按常规方式切换一次。

**无法自动恢复时再手动切换。** 关闭工作台不会结束后台对话。

1. 保存草稿和 Shell 中的工作，按 `Ctrl+]` 释放输入权。用 `Alt+J` 查看任务，`Alt+I` 核对回执，等待任务完成。
2. 空闲的客户端也算活跃会话。对仍在运行的客户端，确认历史已保存，再从客户端内部正常退出。**不要点 Close**，它会移除窗口，可能导致无法自动恢复。Shell 进程无法恢复。
3. 退出旧工作台，在 MAID 外新开 PowerShell。用 `maid --diagnose` 核对程序路径和项目索引，再运行 `maid --prepare-host-upgrade` 切换默认安装工作区的宿主。若仍提示 **Kept**，先检查阻塞原因。如果宿主版本较新或版本无法验证，请保留宿主。
4. 运行 `maid`，另开终端执行 `maid --diagnose`，确认显示 **Host: compatible**。核对恢复的窗口和任务，未自动重开的已保存对话可从 Resume 恢复。更多排查步骤见 `maid --secretary-guide`。

### 界面与视觉分层

工作台采用极简的 **3 对象左树右视口**（置顶秘书 / 项目 / 对话窗口），正文只展示数据与控件，快捷键提示统一收口在最底部 1 行随焦点动态切换：

![MAID v0.11.2 Windows 原生终端工作台实机截图](docs/images/workbench-overview.png)

截图来自 Windows 下实际运行的 MAID，使用示例项目和对话。

窗口宽度达到 72 列时，左侧边栏默认常驻。低于 72 列时，点击右上角的 **[Conversation]** 或 **[Projects]**，即可在两个全宽视图间切换。进入对话默认只读。

通过边框与配色区分三种状态：
- **管理与预览态**：冷青色圆角细线框（`╭─╮`）+ 柔和深灰蓝底色，上方摘要与下方终端以 `── Terminal preview ──` 清晰隔开；
- **聚焦只读态**：**琥珀黄双线框**（`╔ LIVE · READ ONLY ══╗`）+ 原生终端底色，防止误触输入；
- **解锁输入态**：按 `Enter` 切换为**鲜绿色双线框**（`╔ LIVE · TYPING ══╗`），按 `Ctrl+]` 锁回只读，`Ctrl+B` 随时折叠/展开左侧边栏。

![聚焦活终端：鲜绿色双线框 LIVE · TYPING 与常驻左侧项目树](docs/images/workbench-live-typing.png)

### 远程终端

在首页按 `?` 查看 **Remote mode**。按 `R` 或点底栏的 **Remote mode**，可在自动、开启和关闭之间切换，只影响当前窗口。自动模式识别 UU 远程 CMD、SSH 和 Windows 远程桌面。也可以在启动前设置 `MAID_LOW_TRAFFIC=1` 开启远程模式，或设为 `0` 关闭。

远程模式在空闲时降低刷新频率。远程只读窗口自行折行，开始输入后，客户端才会适配该窗口的尺寸。要恢复本机大屏显示，在输入端点底栏 **Ctrl+] Read only** 或按 `Ctrl+]`，然后将本机对话切到前台并回到最新输出。工作台会自动重试，也可以在本机预览或只读对话中按 `Ctrl+L` 重绘并重试。

安装版的 `maid.cmd` 在两个通道都会请求启用 Codex 选中复制和 Claude 防闪烁，保留已有的 `MAID_CODEX_COPY_ON_SELECT` 和 `CLAUDE_CODE_NO_FLICKER` 设置。若想沿用 Codex 自身的复制配置，在启动宿主前将前者设为 `0`。直接运行 `maid.exe` 会跳过启动器的默认设置。

无法拖选时，在只读对话中按 `Y` 打开复制视图。用方向键和空格标记行，或按 `A` 全选当前屏幕，按 `C` 复制到 Windows 剪贴板，按 `Esc` 返回。手机能否直接粘贴取决于远程客户端的剪贴板同步功能。

### 核心能力

- **跨窗口消息与任务**：按 `Ctrl+K` 或点击 `[Send message]`，再点左栏选择目标。`Message` 不要求回执，`Task` 请求回执，`Task + return` 还会在源窗口显示摘要。Codex 和 AGY 默认在空闲且输入框为空时接收新消息。其他客户端请在目标窗口的 `[Receiving]` 中选择 `Allow limited`。升级前已排队的任务沿用原规则。

![跨窗口消息与任务：Send message 表单、直接点选左栏目标与 Message / Task / Task + return 模式](docs/images/workbench-send-task.png)

- **角色台账与跨项目交接**：按 `Alt+E` 打开三段式角色表单编辑 `Role / Task / Handoff note`（含直观示例占位提示），已分配角色会直接以标签显示在左侧边栏和目标选择器中；按 `Alt+T` 跨项目交接给已有或新建会话（拒绝静默覆盖已有资料）。

![角色与交接台账：三段式独立输入框与示例占位提示](docs/images/workbench-edit-role.png)

- **后台宿主保活、跨进程续接与版本热升级**：关闭工作台后后台活会话继续运行，重开或多前端并排连接均可无缝续接，单写入者租约防止并发抢写；新版前端启动时若检测到空闲旧版宿主会自动热替换，空闲宿主超时自动回收。
- **真彩继承、可拖拽分隔线与自适应窗格**：子客户端自动继承终端真彩偏好，可拖拽中线调整边栏宽度；只读视图在最大化/全屏时自动重绘并同步扩展，缩窄时本地重排保留历史滚动缓冲。
- **分屏固定、终端搜索与 Git 变更审查**：按 `Alt+V` 固定对照会话并用 `Tab` 切换分屏，`Ctrl+F` 搜索终端历史输出，`Alt+D` 查看当前项目 Git 改动（`W` 从 `HEAD` 新建 worktree，`V` 派发给同项目另一 AI 会话审核）。
- **秘书目录自由选择**：按 `S` 配置全局秘书，可用 `←/→` 在推荐目录与已登记项目间往返，或按 `Enter` 自由浏览任意目录（含 `[✓] Use this folder`、`.. (Parent folder)`、`.. (Drives)` 与 `Ctrl+L` 地址栏）。
- **新建或续聊**：按 `N` 新建对话，按 `A` 查找当前项目的历史对话。遇到 `Busy` 时，Codex 按 `Enter` 恢复；Claude Code 和 Antigravity CLI 按 `Shift+Enter` 尝试原生恢复。避免在两个窗口同时发送消息。
- **阅读或关联**：按 `V` 阅读 Codex 或 Claude 保存的消息。按 `L` 将对话固定到侧栏，或关联到选中的旧条目。External 用于识别已打开的窗口，MAID 不读取 Herdr 终端画面。

![Claude Code 对话已被占用：Enter 只读查看，Shift+Enter 尝试原生恢复](docs/images/workbench-resume.png)

### 常用快捷键

| 快捷键 | 作用 |
|---|---|
| `↑ / ↓`、`← / →` | 移动导航与表单字段 / 切换选项；目录浏览器中 `←` 返回上一级（根目录退回盘符列表） |
| `Enter` / `Esc` | 进入对话、解锁只读输入、确认操作 / 全页面统一返回上一级 |
| `Ctrl+]` / `Ctrl+B` / `Ctrl+L` | 退回只读 / 折叠或展开左侧边栏 / 重绘预览或只读对话，在目录浏览器中编辑路径 |
| `Y` | 在只读对话中打开复制视图 |
| `N` / `S` / `P` / `A` | 开新对话 / 秘书设置 / 添加项目目录 / 查找历史对话 |
| `Alt+E` / `Alt+T` / `Delete` | 编辑角色与任务 / 跨项目交接 / 关闭会话或移除项目索引（含二次确认） |
| `/` / `Alt+I` / `Alt+J` | 搜索项目、客户端或角色（Resume 页搜索历史标题） / 打开待办 / 近期任务 |
| `Alt+V` + `Tab` / `Ctrl+F` / `Alt+D` | 固定并切换分屏 / 搜索终端历史 / 查看 Git 改动（`W` 建 worktree、`V` 发起审核） |
| `V` / `L` / `Shift+Enter` / `R`（`A` 页） | 阅读保存的消息 / 固定或关联历史 / 占用态尝试原生恢复 / 刷新列表 |
| `PgUp / PgDn` / 鼠标滚轮 | 滚动鼠标所在区域（不抢占左侧导航栏） |
| `?` / `Q` | 打开快速指南与索引来源 / 在首页退出工作台（后台会话继续存活） |

---

## 二、可选 Python CLI 与 AWO 进阶工作流

**本地进度清单（仅源码版）**：将已授权的 `workspace_status`（`progress=true`）返回值以 UTF-8 JSON 传给 `python -X utf8 tools/secretary_progress.py` 的标准输入。清单列出每个非秘书窗口最近五条入站记录中的任务、角色、投递编号、阻塞原因与下一步。已回复不等于已验收。普通 JSON 的审核状态始终为待核对，只有本地控制器能关联已核实的 AWO 证据。详细清单仅供本地查看。

追加 `--handoff` 可按窗口查看交接清单，包含离线窗口。当前任务和交接备注与近期投递记录分开显示。`no_recent_task_evidence` 表示最近五条入站记录中没有任务，不能据此判断更早的工作已完成。交接内容仅供本地查看，不转发到私聊。

本地审核端调用 `review_snapshot` 核对 AWO 证据和宿主回执后，可将结果交给 `progress_report` 或 `handoff_report`。此时 `review_evidence` 列出任务、回执序号、事件和轮次。父轮证据冲突时，返工标为待核实。直接读取 JSON 的命令行不会采信其中的审核声明。

**离线体验秘书私聊（仅源码版）**：在仓库根目录用 Python 3.10+ 运行 `python -X utf8 tools/secretary_demo.py qq`，将 `qq` 换成 `weixin` 即可模拟微信。换成 `both` 时，两个独立工作账号共用临时账本。模拟私聊消息时先写平台名。例如先输入 `qq draft q.md 撰写报告`，再输入 `weixin confirm`，微信无法确认 QQ 草稿。输入 `qq confirm` 可在本地确认。

在 `both` 模式下，先用 `qq projects` 或 `weixin projects` 查看项目，再试 `qq status demo`、`qq tasks demo` 或 `weixin files demo`。只显示本地绑定时明确允许列出、且仍有查询权限的项目名。已有绑定默认不开放列表。

私聊确认后，在本机控制台输入 `:pending qq` 或 `:pending weixin`，核对工作账号、发送人、目标角色与窗口、正文、输出文件及剩余秒数，再复制对应的模拟命令。过期、目标实例已变化或本机已批准的草稿不会列出，即使队列尚未返回应答。

拒绝单条草稿：输入 `:reject qq <编号> <原因>`，微信用 weixin。原因仅保存在本机账本。重放确认不能撤销拒绝，如需重新审核请新建草稿。演示退出时会删除临时账本。

私聊重新绑定后，请发送新消息。即使重启，离线账本也会拒绝同一平台、工作账号和私聊对象在旧绑定下已登记的消息。其他账号可以独立使用相同编号。

自定义离线绑定时，按登记的完整项目标识查询，保留中间的空格。例如 `status AI 组` 只查询 `AI 组`，不会匹配 `AI`。无需加引号，首尾不要留空格。

对于退回的任务，本地清单保留原审核决定，并列出已核实的下一轮窗口和投递编号。关联缺失或不唯一时，仍提示核对返工。私聊审核查询只返回各状态数量。

单平台示例：

```text
status demo
tasks demo
reviews demo
alerts demo
files demo
draft new.md 撰写项目报告
confirm
quit
```

`tasks demo` 中的 replied 只表示收到回执。单独授权的 `reviews demo` 按待审核、退回返工、验收通过、待核对统计 AWO 轮次。两条命令都只查看每个获准窗口最近 5 条入站记录。原图退回、修正版通过算两轮，缺少审核证据时显示 unknown。示例模拟一轮待审核。

`alerts demo` 汇总每个获准窗口最近最多 8 条提示。工作后回到空闲不代表审核通过，历史审批提示也不代表当前仍需审批。查看当前状态请用 `status demo`。示例单独开启了提示查询权限。

示例项目和账本均为临时数据。文件查询只返回登记信息，`confirm` 仅确认最近的有效草稿，不派发任务。退出后清除示例数据。无需登录，不连接真实账号或本机宿主。

要模拟本地批准和回执，复制 `confirmed:` 后面的编号，在演示控制台输入 `:simulate qq <编号>` 或 `:simulate weixin <编号>`。双平台模式下也不要再加平台前缀。模拟回执只返回原会话一次，不执行任务、不创建目标文件，也不代表审核通过。

> 以下能力按需启用，适合需要**知识库只读学习、草稿审批门禁、共享调度与独立审核证据链**的用户；MAID 与 [AWO](https://github.com/cgy0071/agent-workflow-orchestrator) 为两个独立项目，各自发布更新。

### 工作流概览

![从请求到独立审核](docs/images/maid-overview.zh-CN.svg)

你向秘书说明目标与边界后，秘书先给出**未派工草稿**（列明项目、允许修改的文件与验收脚本）；**只有你明确确认后才会派工**。后台执行与独立审核可交由兼容的 AWO 引擎完成，最终由秘书按 [秘书汇报规范](SECRETARY.md) 汇总结论与证据编号。

### 让 AI 帮你一键部署 Python CLI 环境

将以下提示发给本地 AI 助手（Codex、Claude Code、Antigravity CLI 或 Cursor）即可自动完成安装与只读自检：

~~~text
请按 MAID 仓库里的 docs/setup.zh-CN.md 帮我部署环境。
先检查本机的 Git、Python 3.10+ 和已安装的 AI 客户端；问清楚我要装在哪个目录，只在新子目录里使用手册指定的正式版本。
装完后只运行 maid.py doctor 做自检，确认后端连接正常。
不要改动我现有的项目、账号或密钥，不要发起付费模型调用或真实派工。
最后告诉我检查结果和下一步该运行什么，等我决定。
~~~

### 直接跟 AI 怎么说

| 我想做什么 | 可以直接这样说 |
|---|---|
| 扫描本机工具 | 帮我扫描本机的原生 CLI，生成一份私用的 `lanes.json`。如果文件已存在，就列出可用通道，不要覆盖。 |
| 只学习，不派工 | 单独打开知识库。我已懂缓存命中，想学什么时候该淘汰缓存项。把有出处的原文和你的解释分开，最后出一道自测题。不要派工。 |
| 把原文带入草案 | 用我选中的那段原文，不要用你的类比。先确认目标任务有权读取，再给我看带出处和位置的草案，先别执行。 |
| 按主题找资料并指定通道 | 帮我查有权读取的缓存性能测试报告，先让我选依据，再为我指定的执行通道起草任务。只允许修改 `src/app.py`，等我确认后再派工。 |
| 看结果，按意见返工 | 给我看结果卡：改了什么、测了什么、还差什么？是刚交付，还是已通过审核？如果审核要求返工，只为列出的问题准备新一轮，并保留上次意见供我对照。 |
| 接手中断的任务 | 先只读查看最后回执和未提交改动，告诉我原执行者还能不能写。列出现在可选的做法：继续、我手动接手，或换通道重派。等我选。 |

### 核心模块与常用命令

1. **多客户端秘书直连**（内置 `agy`，Claude Code / Codex CLI 使用仓库自带 JSON 配置）：
   ~~~powershell
   python maid.py --thread ./chat-agy chat --secretary agy
   python maid.py --thread ./chat-claude chat --secretary ./examples/secretary-claude.json
   python maid.py --thread ./chat-codex chat --secretary ./examples/secretary-codex.json
   ~~~
2. **先看草稿，确认再派工**：
   ```powershell
   python maid.py request --profile <配置> --thread <任务目录> --secretary agy "修复 app.py 的求和函数"
   python maid.py --thread <任务目录> start --confirm-execute   # 核对草稿无误后再派工
   python maid.py --thread <任务目录> status                    # 随时查进度、审核结论与证据编号
   ```
3. **探测工具、知识库学习与按主题起草**（配置文件示例见 [学习指南](docs/study.md)）：
   - 探测本机通道：`python -B maid.py doctor --lanes`（已有文件时附 `lanes.json` 校验，不授予权限）
   - 独立学习模式：`python -B maid.py study --library library.json --target target.json --draft-out draft.json`（支持 `ask` 追问、`open 1` 回看原文、`draft 1` 将原文选段带入草案；仅学习可省略目标与草案参数）
   - 按主题找依据：`python -B maid.py request --query "inference latency" --target target.json --out draft.json`
   - 普通任务指定通道：`python -B maid.py request --profile profile.json --thread THREAD --lanes lanes.json --lane codex-default "Review the examples"`（勿与 `--query` 混用）
4. **多项目运行、返工与中断接手**：
   以下命令均接在 `python -B maid.py runs --index projects.json --project PROJECT --run RUN` 之后：

   | 命令参数 | 用途 |
   |---|---|
   | `prepare` | 准备索引中的运行（带引用时须配置 `evidence_route` 授权） |
   | `start --confirm-execute --draft draft.json --draft-digest SHA256` | 核对选段并填入 `draft_sha256` 后确认派工 |
   | `status` | 查看改动、检查与剩余项（交付、审核通过、合并分别显示） |
   | `session --action records` | 查看交付记录与工作区；受支持时可换为 `focus` 或 `resume` |
   | `rework` | 按审核意见准备关联返工，用 `status --rework-attempt` 核对后确认派工 |
   | `recover` | 中断后只读查看最后回执、未提交改动与可用接手方案 |
   | `recover --handoff reassign --state-version VERSION --lanes lanes.json --reassign-lane LANE --confirm-execute` | 准备换通道接手；先用 `status --handoff-attempt` 核对再决定是否启动 |

   ![切换项目，也能找回原任务](docs/images/maid-multiproject.zh-CN.svg)

   ![一份资料，两次读权限核验](docs/images/maid-knowledge.zh-CN.svg)

5. **共享调度与秘书收件签收**：
   - 共享调度状态：`python maid.py shared --index <索引.json> --project research status --task T-A`
   - 收件签收（需支持 inbox 的 AWO 后端）：`python maid.py inbox wait --dir INBOX --archive INBOX/read`（等待一份 UTF-8 Markdown/JSON 简报并原子归档；退出码 `0` 已签收、`1` 超时、`2` 错误）

---

## 三、始终由你掌控的三件事

1. **角色自由搭配**：秘书与执行者各自独立，互不绑定。
2. **修改范围可控**：每项任务边界清晰，允许修改的文件由你确认。
3. **以审核与回执为准**：不轻信单方口头汇报，以显式回执、独立审核结论和证据编号为准。

## 深入阅读

- [Windows 工作台入门指南](docs/windows-workbench.zh-CN.md) · [Rust 工作台源码](workbench/)
- [Python CLI 完整安装与排错手册](docs/setup.zh-CN.md) · [常见排错](docs/setup.zh-CN.md#常见问题排查)
- [独立知识库学习指南](docs/study.md) · [秘书汇报规范](SECRETARY.md)
- [AWO 后台工作流与独立审核引擎](https://github.com/cgy0071/agent-workflow-orchestrator/blob/main/README.zh-CN.md)


## Windows 提示音

宿主默认在工作转为稳定空闲时播放系统信息音，明确需要审批时播放警告音。依据客户端画面判断，停止工作不代表任务验收成功。多个前端共享提醒。在项目索引旁的 native-workbench-state/host-*/ 下对应宿主目录创建空文件 mute-sounds 即可静音，移除后恢复，无需重启。

只想听审批提示时，在同一目录创建空文件 `mute-sounds.finished`；只想听工作结束提示时，创建 `mute-sounds.approval`。全局静音优先。多个窗口同时触发时，未静音的审批优先。静音不影响秘书的提醒记录，取消静音后不会补响。
