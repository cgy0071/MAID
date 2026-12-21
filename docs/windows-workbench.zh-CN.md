# Windows x64 工作台

## 让秘书检查工作区

按 S 设置秘书，选择可执行命令的 AI 客户端，然后问“哪些项目有任务积压？哪些窗口正在等回执？”秘书可只读查询当前宿主管理的窗口、角色、活动状态和输入权占用。查询结果不含聊天正文。普通窗口改名为秘书不会获得权限。

升级后，若安装器提示宿主兼容，可保留现有对话。若秘书查不到状态，先核对宿主是否已更新。离线手册可运行 `maid --secretary-guide` 查看。

## 对照与查找对话

在托管对话的预览或只读模式按 Alt+V 固定当前窗口，再选另一条对话即可上下对照。按 Tab 或点击下方窗格交换位置。两个窗格独立滚动，下方窗格不能输入或调整客户端尺寸。再按 Alt+V 取消固定。小于 72 列或 17 行时，下方窗格自动隐藏。

按 Ctrl+F 查找当前终端缓冲区的快照，最近内容在前，最多读取 1 MiB。选中结果后按 Ctrl+C 复制完整一行，Esc 回到实时画面。输入模式下这些按键交给客户端。正常退出会在本地保存侧栏宽度和托管窗口标识，重开时不会恢复输入权，也不会重启已丢失的客户端。

## 本机和远程终端共用一个对话

在首页按 `?` 查看当前窗口的远程模式。按 `R` 或点底栏 **Remote mode**，在自动、开启和关闭之间切换。自动模式识别 UU 远程 CMD、SSH 和 Windows 远程桌面。也可以在启动前设置 `MAID_LOW_TRAFFIC=1` 开启远程模式，或设为 `0` 关闭。

远程只读窗口自行折行。进入输入模式后，客户端才会适配该窗口的尺寸。要恢复本机大屏，在输入端按 `Ctrl+]` 或点底栏 **Read only**，然后将本机对话切到前台并回到最新输出。必要时在预览或只读对话中按 `Ctrl+L` 重试。保留原对话即可。

如果无法拖选，在只读对话中按 `Y`，用方向键和空格标记行，或按 `A` 全选当前屏幕。按 `C` 复制到 Windows 剪贴板，按 `Esc` 返回。跨设备粘贴需要远程客户端支持剪贴板同步。

## 用 PowerShell 安装或升级

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1 | iex"
```

首次安装默认使用稳定版。安装后始终用 `maid` 启动，`maid install preview` 切到预览版，`maid install stable` 切回稳定版。`maid update` 更新当前通道。两个通道共用真实项目和会话数据，试用示例请运行 `maid --demo`。

这些命令由安装器生成的 `maid.cmd` 提供。旧安装需先重跑上方命令。安装时也可指定 `-Channel preview`。切换通道不会回滚项目数据，也不会强制切换运行中的宿主。若 `maid --diagnose` 显示宿主较新，请切回预览版，等工作结束后再降级。

打开新终端，先运行 `maid --version` 确认版本，再输入 `maid` 启动。安装器从 GitHub 下载所选通道的 Windows ZIP，核对 GitHub 提供的 SHA-256 后才切换入口。以后重跑同一条命令即可升级。程序默认安装在 `%LOCALAPPDATA%\MAID\workbench`，各版本共用同一个 `maid-data` 目录。旧宿主有活会话时可以继续使用。

如果旧宿主支持保存恢复信息，MAID 会尝试正常退出经「恢复」打开、仍处于空闲且尚未接收任何输入或任务的 Codex 对话。新版宿主会以只读方式打开同一对话，并保留角色和交接信息。其他已绑定历史的对话，可在完成工作后从客户端内部正常退出，升级后会重新打开。工作台的「关闭」则会移除窗口。

有窗口占用输入权、任务未结，或旧宿主不支持恢复时，MAID 会等待。安装器只检查当前安装所用项目索引的后台宿主；打开工作台可查看具体阻塞原因。升级不会接管或关闭外部 Herdr 窗格。

如果 `maid --version` 仍是旧版本，可用 `where.exe maid` 或 `Get-Command maid -All` 查找排在前面的旧入口，也可以直接运行 `%LOCALAPPDATA%\MAID\workbench\bin\maid.cmd`。

如需自选目录，可[下载并查看 install.ps1](../install.ps1)，在本地运行时附加 `-InstallDir 'D:\Tools\MAID'`。首次安装时可用 `-DataDir 'D:\OldMAID\maid-data'` **原地沿用**旧便携版的数据。后续升级指定同一个安装目录即可。`-NoPath` 保持 PATH 不变，`-Version v0.4.1` 可指定某个正式版本。

## 使用便携 ZIP

从 MAID 仓库的 Releases 选择 Windows 工作台 ZIP（旧的迁移验证包不是应用），完整解压到自己可写的目录，双击 maid.exe，或在该目录的 PowerShell 中输入 ` .\maid.exe`。试用本地 Shell 不需要 Python、AWO、Herdr 或 AI 账号。想从任意目录输入 maid，可将解压目录加入用户 PATH，再打开新终端。

选「+ Add project」添加目录，按 N 新建 Local Shell。Enter 打开只读会话，再按 Enter 开始输入，Ctrl+] 交还输入权，Esc 返回左栏。关闭前端不会关闭正在运行的会话；从同一安装目录重开即可找回。按 ? 查看帮助。

**秘书与会话。** 选中 Secretary，按 Enter：秘书运行时会打开只读对话，未运行时会打开设置。**Close** 会结束本机会话的进程；**Unbind** 只解除外部窗口与 MAID 的关联，原客户端继续运行。在项目上按 **Delete** 只移除登记，磁盘文件保留。

### 开新对话、续聊和旁观

- **N / New chat** 在当前项目目录启动一段新对话。
- **A / Resume** 列出归属当前目录的 Codex、Claude Code 和 Antigravity CLI 历史对话。选中后按 Enter，由 MAID 后台恢复。打开时是只读，按第二次 Enter 开始输入。关闭前端后仍可继续运行，也可以设置角色、接收任务。
- **A / External read-only** 关联已配置外部来源的窗口，例如 Herdr。按 Tab 或点击分组名即可切换。输入仍在原窗口操作。

打开列表只读取本地历史，不发送提示词。**In MAID** 表示已有 MAID 宿主管理这段对话；如果就在当前宿主，按 Enter 会打开原视图。**Client in use** 表示原客户端仍报告占用，关闭窗格后后台进程仍有可能持锁。**Lock unverified** 表示锁状态无法核验。检查原客户端或本地资料访问权限后，按 **R** 刷新。MAID 在启动前会复查，不会删除客户端锁文件。部分外部客户端没有提供当前会话 ID。项目归属无法确认的记录不会显示。

确认弹窗默认选中 **Cancel（取消）**，直接按 Enter 就会取消。要执行操作，请点击 **Close（关闭）**、**Unbind（解绑）** 或 **Remove（移除）**，也可以用左右键选中所需按钮，再按 Enter。

用 `maid --demo` 打开独立示例。示例数据保存在程序旁的 maid-demo-data；普通首次启动默认在 maid-data 建空项目索引。将程序放在个人可写目录；升级前备份数据，卸载前先关闭活动会话。

**试一次任务回执：**在示例里建两个 Local Shell，从第一个点 Send task，选第二个，开启 Auto-return，内容填 `maid reply {task_id} demo-ok`，确认发送。第二个 Shell 执行后，第一个会话便能看到摘要。只用练习 Shell 测试：发给 Shell 的文字会被当作命令执行。另一前端正在输入时任务会等待。也可运行 `maid --pty-smoke` 单独验证终端。

**允许接收排队任务。** 打开目标对话，确认客户端空闲且输入框没有草稿。用 Ctrl+] 交还输入权，再点 **Allow next task**，默认在 5 分钟内放行 1 项。Codex、DSH 和 Windows Local Shell 支持多项，也可选 **Unlimited** 加 **Until stopped** 持续放行。队首任务可能立即送入；后续任务必须等上一项回执，并能识别到空闲且无草稿的输入框。无法核验输入框的客户端仍逐项确认。**Stop receiving** 撤销后续放行；手动输入、关闭会话或重启宿主也会清除许可，已送出的任务可继续完成。

**按需使用 Python：**学习、检索和 AWO 工作流仍见仓库内的 docs/setup.zh-CN.md。若要从工作台命令调用，分别以 MAID_PYTHON 和 MAID_CLI_SCRIPT 指定 Python 与仓库 maid.py 的绝对路径；证据工作流以 MAID_AWO_ROOT 指定 AWO v1.3.0，PDF 学习另需 pypdf。工作台不会替你安装客户端或登录账号。

从源码构建：在带 Rust stable MSVC 与 Visual Studio C++ 构建工具的 Windows x64 上，进入 workbench 目录运行 `cargo test --locked` 和 `cargo build --release --locked`。发布时从仓库根目录运行 `python tools/package_windows.py`，脚本会重新构建并重映射本机路径，然后生成含许可证和校验值的 ZIP。

## 复查一条未收到回执的任务

任务正在写入终端时，工作台显示 **Submitting（提交中）**。**Sent（已写入终端）** 只表示终端输入已写入，模型是否接受或完成仍要看回执。如果信任、更新或审批弹窗打断了提交，请先检查目标窗口有没有未发送的草稿，再决定是否重试。

在源码目录运行 `python tools/observe_receipt.py <window-tasks.sqlite3> <原任务ID>`，数据库选发出该任务的工作区那一份。加上 `--expect "demo-ok"` 可比对测试摘要，正文不会打印。查询不会启动宿主、发送输入或重新派工。退出码：0 表示已完成（如指定摘要，也已匹配）；1 表示失败或摘要不符；2 表示找不到任务或无法读取数据库；3 表示仍在排队或已投递，尚未签收。

如果发送端提示目标客户端正在请求授权，请打开目标对话，检查是否正在询问要不要调用回执工具。愿意提交这笔摘要时，在客户端选择仅允许本次调用，再回到发送端查看原任务。等待期间不用重发；只有收到匹配的回执，任务才会变为 done。

如果原任务一直没有回执，先查看目标窗口，再打开该窗口上的 **Review receipt（检查回执）**；只读模式也可按 Alt+R。弹窗默认 **Keep waiting（继续等待）**。选择 **Stop waiting（停止等待）** 会保留原任务并标记为未核实完成，对话保持打开，不会发送输入。确认目标输入框空闲后，重新选择 **Allow next task** 才会继续派送排队任务。

## 退出后恢复对话

Ctrl+C 由客户端处理。看到 **CLIENT EXITED** 后，可直接点击聊天区的 **Restart**。在文档分屏中，点击 **Open recovery** 或按 Esc 可以查看其他操作。若显示 **New chat**，表示未核实原对话历史；新对话保留角色、任务和交接备注。需要原消息时，请先检查历史记录。**Close** 会移除窗口。

## 对话中的文件链接

点击项目内的 `src/main.rs:42`、`src/main.rs:42:8` 或 `notes.md#L42`，即可在只读源码视图查看第 42 行。可识别列号，但不高亮具体列。不带行号的 Markdown 默认打开预览，按 `V` 切换视图。

## 提示音

工作状态稳定回到空闲时，宿主播放 Windows 信息音；需要审批时播放警告音。空闲不代表任务已验收。运行 `maid --secretary-guide` 查看如何静音。

## 检查项目变更

选中仓库根目录或其对话，按 Alt+D 查看已跟踪文件的差异，按 R 刷新。未跟踪文件只显示名称。按 W 后按 Enter，MAID 会从 HEAD 创建新分支，并在项目索引旁建立工作树。现有修改保留在原目录。

在运行中的项目对话里按 V，选择同项目内另一条由 MAID 管理的 AI 对话并确认。MAID 会在审核请求入队前再次检查预览。排队期间工作区仍可变化，发起审核不会冻结文件，也不代表审核通过。

## 检查已安装的客户端

运行 `maid --clients` 查看 MAID 找到的启动器、历史恢复支持情况，以及哪些客户端可在明确授权后接收多次任务。此命令不检查登录状态或模型访问权限。`maid-install.json` 中的相对配置路径和索引路径以可执行文件所在目录为基准。

参见[开发路线图](roadmap.zh-CN.md)和[项目技能设计与文件管理示例](project-skills.zh-CN.md)。
