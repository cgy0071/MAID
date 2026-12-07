# Multi-Agent Inter-harness Dispatch · 你的多智能体项目秘书

[English](README.md) | 中文

同时推进好几个代码或科研项目时，你不用在十几个终端之间来回切窗口、反复核对 AI 改了哪里。**MAID 是你的多智能体项目秘书**：你只需要和一位秘书对话，交代目标和边界，它会帮你整理需求、起草任务单、等你点头后再派工，并在完成后把审核结果和证据整理好汇报给你。

**开发验证包（不是 MAID 应用）：** [下载离线迁移测试](https://github.com/cgy0071/MAID/releases/tag/native-host-m3-preview.1)，用示例任务试用升级和回退。无需安装 Python 或登录账号。

打开[独立知识库学习入口](docs/study.md)，选一篇 PDF、一份 Markdown 笔记或已授权项目文档，说明想学什么。学习时可以追问、回到原文，或保存自己的理解。

## Windows 原生终端工作台（v0.4.0 · 开箱即用）

**MAID v0.4.0 正式版**已发布于 [GitHub Releases (v0.4.0)](https://github.com/cgy0071/MAID/releases/tag/v0.4.0)，提供极轻量的 Rust 原生终端工作台（TUI），[完整 Windows 入门指南](docs/windows-workbench.zh-CN.md) 与 [Rust 源码](workbench/) 均已包含在本仓库中：

1. 在发布页下载 `MAID-0.4.0-windows-x64.zip` 并**完整解压**。
2. 直接双击 `maid.exe` 启动（或在终端运行 `maid.exe --demo` 进入隔离示例，运行 `maid.exe --pty-smoke` 做本地终端自检）。
3. 新建会话选择 **Local Shell** 即可试用，无需安装 Python、AWO、Herdr 或登录模型账号；已安装 Codex CLI、Claude Code 或 Antigravity CLI 时可直接选用。

### 界面结构一览

工作台采用极简的 **3 对象左树右视口**（置顶秘书 / 项目 / 对话窗口），正文只保留数据与控件，快捷键说明统一收口在最底部 1 行随焦点动态切换：

```text
╭─ MAID ─────────────────────────╮ ╭─ App / shell #1 ─────────────────────────────────────╮
│   !1 Secretary                 │ │ [Send task] [Open] [Role] [Transfer] [Close] [Ready] │
│ Projects (2)                   │ │ Running | Planner                                    │
│   App                          │ │ Reply: demo-ok                                       │
│ > !1   ● shell #1              │ │ ── Terminal preview ──────────────────────────────── │
│   Docs                         │ │ MAID local shell ready.                              │
│     ● shell #2                 │ │                                                      │
│   + Add project                │ │ E:\workspace\App>                                    │
╰────────────────────────────────╯ ╰──────────────────────────────────────────────────────╯
 Enter Open   E Role   T Transfer   Delete Close/unbind   PgUp/Dn Scroll   ? Help   Q Quit
```

进入对话后**左侧边栏默认保持常驻**，通过边框形态与配色一眼区分三种状态：
- **管理与预览态**：冷青色圆角细线框（`╭─╮`）+ 柔和深灰蓝面板底色，上方摘要与下方终端用 `── Terminal preview ──` 清晰隔开；
- **聚焦只读态**：**琥珀黄双线框**（`╔ LIVE · READ ONLY ══╗`）+ 纯净终端原生底色，防止误触输入；
- **解锁输入态**：按 `Enter` 切换为**鲜绿色双线框**（`╔ LIVE · TYPING ══╗`），按 `Ctrl+]` 随时锁回只读，按 `Ctrl+B` 折叠/展开左侧边栏。

### 工作台核心特性与快捷键

- **后台宿主保活与跨进程续接**：关闭工作台后后台活会话继续运行，重新打开或并排打开多个前端均可无缝续接，单写入者租约防止并发抢写。
- **秘书工作目录自由选择**：按 `S` 配置全局秘书，可用 `←/→` 在推荐目录与项目间往返，或按 `Enter` 打开目录浏览器（含 `[✓] Use this folder`、`.. (Parent folder)`、`.. (Drives)` 与 `Ctrl+L` 地址栏），不限定在已有工程内。
- **鼠标直点跨窗口派发与自动回传**：点击 `[Send task]`，直接点击左栏目标窗口指定接收方，支持 `{task_id}` 自动替换与忙时安全排队；目标窗口完成后执行 `maid reply <task_id> <摘要>`，结果自动返回源窗口摘要区并在左栏点亮 `!1` 提醒（不污染命令行）。
- **角色台账与跨项目交接**：按 `E` 编辑 `Role / Task / Handoff note`，按 `T` 跨项目迁移到已有或新建会话（目标已有资料时拒绝静默覆盖）。
- **安全防呆**：按 `A` 只读接入外部会话（动作栏区分 `[Unbind]` 与原生 `[Close]`），按 `Delete` 触发二次确认（`Enter` 确认 / `Esc` 取消），按 `?` 随时查看快捷键与当前读取的 `projects.json` 索引路径。

| 快捷键 | 作用 |
|---|---|
| `↑ / ↓`、`← / →` | 导航树与表单切字段 / 切选项；目录浏览器中 `←` 返回上一级（根目录退回盘符列表） |
| `Enter` / `Esc` | 进入对话、解锁只读输入、确认选择 / 全页面统一返回上一级 |
| `Ctrl+]` / `Ctrl+B` / `Ctrl+L` | 退回只读 / 折叠或展开左侧边栏 / 目录浏览器地址栏输入 |
| `N` / `S` / `P` / `A` | 新建对话 / 秘书设置 / 添加项目目录 / 只读接入外部会话 |
| `E` / `T` / `Delete` | 编辑角色与任务 / 跨项目交接 / 关闭会话或移除项目索引（二次确认） |
| `PgUp / PgDn` / 鼠标滚轮 | 滚动右侧对话与预览内容（不抢占左侧导航栏） |
| `?` / `Q` | 打开快速指南与索引来源 / 在首页退出工作台（后台会话保持存活） |

> 下文的 Python 命令行工具按需安装，用于知识库学习与搭配 AWO 的审批/审核工作流。

## 它是怎么运作的

![从请求到独立审核](docs/images/maid-overview.zh-CN.svg)

你和秘书商量好要做什么、属于哪个项目，秘书先交给你一份**任务草稿**——写明目标、允许修改的文件和验收方式。觉得范围不对就打回重写；**只有你明确确认后，任务才会真正派发**。执行和独立审核可交给兼容的后台引擎（如 [AWO](https://github.com/cgy0071/agent-workflow-orchestrator)），完成后由秘书把结果和证据编号汇报给你。

> MAID 与 AWO 是两个独立项目，各自发布和更新；当前文档演示的派工与审核流程搭配兼容版本的 AWO 运行。

## 让 AI 帮你一键部署

不需要自己手动敲一堆安装和配置命令。把下面这段话直接发给你的本地 AI 助手（Codex、Claude Code、Antigravity CLI (agy) 或 Cursor），让它先帮你配好并自检：

~~~text
请按 MAID 仓库里的 docs/setup.zh-CN.md 帮我部署环境。
先检查本机的 Git、Python 3.10+ 和已安装的 AI 客户端；问清楚我要装在哪个目录，只在新子目录里使用手册指定的正式版本。
装完后只运行 maid.py doctor 做自检，确认后端连接正常。
不要改动我现有的项目、账号或密钥，不要发起付费模型调用或真实派工。
最后告诉我检查结果和下一步该运行什么，等我决定。
~~~

## 主要模块与用法

### 1. 多工具秘书交互，随时直连终端
选择你想用的本地客户端担任秘书。在 MAID 仓库根目录运行下面任意一条命令即可。Antigravity CLI (agy) 使用内置选项；Claude Code 和 Codex CLI 使用仓库附带的 JSON 命令配置。需要直接和执行者交流时，仍可打开其终端。

~~~powershell
python maid.py --thread ./chat-agy chat --secretary agy
python maid.py --thread ./chat-claude chat --secretary ./examples/secretary-claude.json
python maid.py --thread ./chat-codex chat --secretary ./examples/secretary-codex.json
~~~

### 2. 先看草稿，确认后再派工
每次需求都会先生成一份未派工的草稿（`dispatched: false`），清楚列出目标项目、允许改哪些文件、用什么脚本验收。没经你确认，不会动你的代码，也不会触发付费执行。

```powershell
python maid.py request --profile <配置> --thread <任务目录> --secretary agy "修复 app.py 的求和函数"
python maid.py --thread <任务目录> start --confirm-execute   # 核对草稿无误后再派工
python maid.py --thread <任务目录> status                    # 随时查进度、审核结论和证据编号（不重派）
```

### 3. 多项目索引与共享调度
用一份本地索引把项目名、任务名和工作目录管起来。你可以随时在多个项目之间切换；关掉终端重新打开，也能直接查回原任务的进度和证据编号。如果同一项目配置了共享调度器，多任务还可以共享执行者、预算和文件写入保护。

```powershell
python maid.py runs --index <索引.json> --project research --run analysis status
python maid.py shared --index <索引.json> --project research status --task T-A
```

![切换项目，也能找回原任务](docs/images/maid-multiproject.zh-CN.svg)

### 4. 按授权只读引用项目资料
如果任务需要参考项目文档或科研笔记，可以在 `request` 中显式指定获准读取的资料（`--directory <目录清单.json> --project <项目键> --material <文档键>`）。起草和准备执行阶段都会重新核验文档版本与权限；一旦撤权，后续请求立即被拒绝。

![一份资料，两次读权限核验](docs/images/maid-knowledge.zh-CN.svg)

### 5. 清晰好懂的进度汇报
秘书向你汇报时，先说“做到哪一步、对项目有什么影响”，把执行者的技术行话翻译成大白话，同时严格保留准确的数据、引文原话、证据编号和未完成事项（详见 [秘书汇报规范](SECRETARY.md)）。

## 直接跟 AI 怎么说

| 我想做什么 | 可以直接这样说 |
|---|---|
| 找到本机工具 | 帮我扫描本机的原生 CLI，生成一份私用的 `lanes.json`。如果文件已存在，就列出可用通道，不要覆盖。 |
| 只学习，不派工 | 单独打开知识库。我已懂缓存命中，想学什么时候该淘汰缓存项。把有出处的原文和你的解释分开，最后出一道自测题。不要派工。 |
| 把原文带入草案 | 用我选中的那段原文，不要用你的类比。先确认目标任务有权读取，再给我看带出处和位置的草案，先别执行。 |
| 按主题找资料并指定通道 | 帮我查有权读取的缓存性能测试报告，先让我选依据，再为我指定的执行通道起草任务。只允许修改 `src/app.py`，等我确认后再派工。 |
| 看结果，按意见返工 | 给我看结果卡：改了什么、测了什么、还差什么？是刚交付，还是已通过审核？如果审核要求返工，只为列出的问题准备新一轮，并保留上次意见供我对照。 |
| 接手中断的任务 | 先只读查看最后回执和未提交改动，告诉我原执行者还能不能写。列出现在可选的做法：继续、我手动接手，或换通道重派。等我选。 |

## 日常任务：从找资料到接手

**查看本机工具**: `python -B maid.py doctor --lanes`

扫描本机 CLI；已有通道文件时，用 `python -B maid.py doctor --lanes lanes.json` 核对名称。发现工具不会授予权限。

**先学习，再决定是否派工**: `python -B maid.py study --library library.json --target target.json --draft-out draft.json`

选资料、说明已懂什么和想学什么。输入 `ask 问题` 追问、`open 1` 回看原文、`draft 1` 把原文选段带入草案。不能选 AI 类比，目标任务也必须有读取权限。只想学习时可省略目标和草案参数。

**按主题找依据**: `python -B maid.py request --query "inference latency" --target target.json --out draft.json`

无需文档 ID。看过出处后输入选段编号、`all` 或 `cancel`。输出文件须用新名字；零命中不会创建草案。

**普通任务指定执行通道**: `python -B maid.py request --profile profile.json --thread THREAD --lanes lanes.json --lane codex-default "Review the examples"`

通道名须已配置且可用作执行者。这与上面的主题检索是两种请求，不要把 `--lane` 和 `--query` 拼在一起。

下表每一行都接在同一条命令后面： `python -B maid.py runs --index projects.json --project PROJECT --run RUN`. 把 PROJECT、RUN 换成索引中的项目和运行名。配置文件示例见[学习指南](docs/study.md)。

| 命令参数 | 何时使用 |
|---|---|
| `prepare` | 先准备索引中的运行；要带入引用，运行配置须有证据读取授权（`evidence_route`）。 |
| `start --confirm-execute --draft draft.json --draft-digest SHA256` | 核对选段后，填入刚才看到的 `draft_sha256` 才确认派工。 |
| `status` | 查看改了什么、查了什么、还剩什么；交付、审核通过、合并分别显示。 |
| `session --action records` | 先找交付记录和工作区；只有绑定的会话支持时，才将 `records` 换成 `focus` 或 `resume`。 |
| `rework` | 审核要求返工时，按意见准备关联尝试。用 `status --rework-attempt` 查看，用 `start --rework-attempt --confirm-execute` 派工。 |
| `recover` | 中断后先查看最后回执、工作区改动和当前允许的接手动作。 |
| `recover --handoff reassign --state-version VERSION --lanes lanes.json --reassign-lane LANE --confirm-execute` | 使用刚查到的状态版本和可用替代通道。此步只准备接手；先用 `status --handoff-attempt` 核对，再决定是否启动。 |

## 始终由你掌控的三件事

1. **角色自由搭配**：秘书和干活的执行者各自独立，互不绑定。
2. **修改范围可控**：每项任务有独立会话，允许修改的文件清单由你亲自拍板。
3. **以审核为准**：不轻信“AI 说改好了”，必须看到独立审核结论和证据编号才算完成。

## 深入阅读

- [完整安装与手动配置手册](docs/setup.zh-CN.md)：包含环境安装、绑定 Git 仓库与配置 profile 的完整步骤
- [多项目管理、共享调度与常见排错](docs/setup.zh-CN.md#常见问题排查)：索引文件格式、跨会话找回与常见报错处理
- [秘书汇报规范](SECRETARY.md)：汇报风格与引文原题禁改要求
- [AWO 后台工作流与独立审核引擎](https://github.com/cgy0071/agent-workflow-orchestrator/blob/main/README.zh-CN.md)：了解后台如何执行隔离运行、独立审核与知识库检索

## 秘书收件与签收

秘书使用仓库命令（不要另写监听脚本）：`python maid.py inbox wait --dir INBOX --archive INBOX/read`。默认在本地等待一份 UTF-8 Markdown 或 JSON 简报，签收入档后返回内容，再调用即可等待下一份。收件箱和归档目录须在支持硬链接的同一文件系统。发送方用唯一文件名，从临时文件原子改名投递。退出码 0 表示已签收，1 表示超时，2 表示错误。归档可用于找回已签收但未播报的简报。 此命令需要支持 inbox 的 AWO 后端。
