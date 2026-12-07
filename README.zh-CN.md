# MAID · Multi-Agent Inter-harness Dispatch

[English](README.md) | 中文

**轻量级多项目 AI 终端工作台与项目秘书。**

同时推进多个代码或科研项目时，你不必在十几个终端窗口间来回切换、反复核对每个 AI 改了什么。MAID 提供两种可独立使用、也可组合的形态：

- **Windows 原生终端工作台（v0.4.0，推荐先试）**：Rust 编写的单文件 TUI，解压即用，**无需安装 Python、AWO 或 Herdr**，统一管理置顶秘书、多个项目和后台活会话。
- **可选 Python CLI 与 AWO 进阶工作流**：面向需要**知识库只读学习**（[study](docs/study.md)）、**先审草稿再派工**以及**独立审核与证据链**的深度场景，可与兼容引擎 [AWO](https://github.com/cgy0071/agent-workflow-orchestrator) 配合使用。

---

## 一、Windows 原生终端工作台（v0.4.0 · 开箱即用）

前往 [GitHub Releases (v0.4.0)](https://github.com/cgy0071/MAID/releases/tag/v0.4.0) 下载 `MAID-0.4.0-windows-x64.zip`：

1. **完整解压**压缩包后，直接双击 `maid.exe` 启动（命令行下可用 `maid.exe --demo` 进入隔离示例，`maid.exe --pty-smoke` 做本地终端自检）。
2. 新建对话选择 **Local Shell** 即可零门槛体验；本机已安装 Codex CLI、Claude Code 或 Antigravity CLI 时可直接选用。
3. 详细说明见 [Windows 入门指南](docs/windows-workbench.zh-CN.md)，也可从本仓库 [Rust 源码](workbench/) 自行构建。

### 界面与视觉分层

工作台采用极简的 **3 对象左树右视口**（置顶秘书 / 项目 / 对话窗口），正文只展示数据与控件，快捷键提示统一收口在最底部 1 行随焦点动态切换：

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
 Enter Open   Alt+E Role   Alt+T Transfer   Delete Close/unbind   PgUp/Dn Scroll   ? Help
```

选中对话后**左侧边栏默认保持常驻**，通过边框与配色一眼区分三种状态：
- **管理与预览态**：冷青色圆角细线框（`╭─╮`）+ 柔和深灰蓝底色，上方摘要与下方终端以 `── Terminal preview ──` 清晰隔开；
- **聚焦只读态**：**琥珀黄双线框**（`╔ LIVE · READ ONLY ══╗`）+ 原生终端底色，防止误触输入；
- **解锁输入态**：按 `Enter` 切换为**鲜绿色双线框**（`╔ LIVE · TYPING ══╗`），按 `Ctrl+]` 锁回只读，`Ctrl+B` 随时折叠/展开左侧边栏。

### 核心能力

- **后台宿主保活与跨进程续接**：关闭工作台后后台活会话继续运行，重开或多前端并排连接均可无缝续接，单写入者租约防止并发抢写。
- **秘书目录自由选择**：按 `S` 配置全局秘书，可用 `←/→` 在推荐目录与已登记项目间往返，或按 `Enter` 自由浏览任意目录（含 `[✓] Use this folder`、`.. (Parent folder)`、`.. (Drives)` 与 `Ctrl+L` 地址栏）。
- **鼠标直点派发与自动回传**：点击 `[Send task]` 后直接点选左栏目标窗口，支持 `{task_id}` 自动替换与忙时安全排队；目标执行 `maid reply <task_id> <摘要>` 后，结果自动回到源窗口摘要区并在左栏点亮 `!1` 提醒（不污染命令行）。
- **角色台账与跨项目交接**：按 `Alt+E` 编辑 `Role / Task / Handoff note`，按 `Alt+T` 跨项目交接给已有或新建会话（拒绝静默覆盖已有资料）。
- **只读接入与安全确认**：按 `A` 只读接入外部会话（动作栏明确区分 `[Unbind]` 与原生 `[Close]`），按 `Delete` 触发二次确认，按 `?` 随时核对快捷键与当前读取的 `projects.json` 路径。

### 常用快捷键

| 快捷键 | 作用 |
|---|---|
| `↑ / ↓`、`← / →` | 移动导航与表单字段 / 切换选项；目录浏览器中 `←` 返回上一级（根目录退回盘符列表） |
| `Enter` / `Esc` | 进入对话、解锁只读输入、确认操作 / 全页面统一返回上一级 |
| `Ctrl+]` / `Ctrl+B` / `Ctrl+L` | 退回只读 / 折叠或展开左侧边栏 / 目录浏览器地址栏输入 |
| `N` / `S` / `P` / `A` | 新建对话 / 秘书设置 / 添加项目目录 / 只读接入外部会话 |
| `Alt+E` / `Alt+T` / `Delete` | 编辑角色与任务 / 跨项目交接 / 关闭会话或移除项目索引（含二次确认） |
| `PgUp / PgDn` / 鼠标滚轮 | 滚动右侧对话与预览内容（不抢占左侧导航栏） |
| `?` / `Q` | 打开快速指南与索引来源 / 在首页退出工作台（后台会话继续存活） |

---

## 二、可选 Python CLI 与 AWO 进阶工作流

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
