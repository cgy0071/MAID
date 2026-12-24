# 内置客户端适配器

MAID 将适配器编译进程序，用户无需安装插件。用 `maid --clients` 查看安装版能力，用 `maid --diagnose` 查看运行中的宿主。能读取历史，不代表可以安全退出客户端。

## 秘书与桥接权限

设置页与指定秘书的 `window_context.secretary_policy.configured_launch_flags` 共用适配器的启动参数。新建和恢复时请求相同限制，只有支持初始化简报的客户端在新建时收到简报。这些参数不能证明文件系统已隔离。秘书只在自己的工作目录内写入。

`BridgeAccess::Messages`（Claude）支持普通消息，`Workflow`（Codex 和 AGY）还支持工作流操作。具备能力不代表已获授权。

## 新增客户端

AGY 和 Claude Code 的任务提示优先要求调用 maid_receipts 的 reply 工具。仅当工具未提供时才使用命令行。已尝试调用、审批被拒、超时或结果不明时，不得通过命令行重复提交。提示不代表客户端实际加载了工具。

普通任务的回执方式在适配器中用 `receipt` 声明：`CodexTool` 和 `DshTool` 指定各自的 MCP 工具，Claude 和 Pi 用 `Bash` 处理程序路径，默认使用 PowerShell。此项不授予桥接权限。普通消息、Shell 直接输入和带约束的工作流投递不经过此格式化步骤。

启用连续接收前先注册 `editor` 探测器。Codex、AGY 检查可见行中的草稿、工作状态和阻塞提示；DSH 检查完整输入框及续行；Windows Shell 由宿主核对光标和路径。仅 Codex、AGY 声明 `automatic=true`，且必须具备输入区探测能力，仍受宿主策略和输入权限制。

在注册行用 `pointer` 声明鼠标行为。默认不启用原生拖选、单击转发或只读态客户端历史滚动。Codex 启用三项；Claude 仅启用原生拖选，拖选期间的滚轮属于选区操作；AGY 显示本地复制提示。客户端上报鼠标事件不代表支持复制。调用处仍须核对实时画面、视口、输入租约和鼠标协议。

可选的 `escape` 序列仅替换 Windows 无修饰键的 Esc 按下事件。AGY 收到一组按下和释放事件，自行判断双击回退。Pi、DSH 声明 `eof_interrupt=true`，将单独的 Ctrl+D 和 Ctrl+C 一样视为可能中断。两项声明都不授权发送按键，也不能据此判定进程已经退出。

在客户端注册行声明可选能力。`idle` 识别空输入框，未声明时探测返回 false。`prompt_limit` 默认检查最近 20 个可见行，AGY 的启动菜单需要检查整个屏幕。`windows_input` 仅在 Windows 上转换手动输入和排队任务的字节，须保留粘贴边界及非文本字节。提交前检查和最终回车由宿主负责。

1. 在 [adapters.rs](../workbench/src/adapters.rs) 注册程序名和可选包名。默认普通启动、单次接收，不开放历史恢复和升级交接。检测安装状态时不能启动客户端。
2. 在 [adapters](../workbench/src/adapters) 中添加只读识别模块。按显示顺序检查当前可见行，测试旧提示、折行、草稿和其他客户端的输出。未知状态不能当作空闲。Hold 暂停投递；Reset 还要求重新授权接收。
3. 如需历史恢复，在 [history.rs](../workbench/src/history.rs) 严格检查项目归属与占用。区分会话 ID 和核验后的文件路径，测试重复记录、文件移动及项目不匹配。
   在适配器注册行指定 `history`。AGY 与 Claude 共用 Owned；Grok 只在新建时分配编号。Pi 和 DSH 支持进程内切换，身份核验失败时释放旧绑定。仅 Pi 定期检查已绑定会话，使用观察器跳过无变化的目录扫描。宿主负责获取恢复锁和保存结果。
4. 在隔离测试中确认输入为空、正常退出、身份一致且仅恢复一个窗口后，才能启用自动交接。手动退出与手动恢复分别声明。
5. 自动交接须在注册表中同时声明 `Managed` 和 [退出协议](../workbench/src/adapters/exit.rs)。协议定义空提示符识别、退出键、可选的二次确认和诊断。没有默认退出键。宿主仍负责身份、输入租约、任务检查及实际按键；只有新画面命中确认条件才能发送第二次按键。诊断文字不会使未知状态变为可退出。

宿主管理权限、接收额度、凭据、进程和写入。识别结果不能直接授权输入。新增启动策略需检查 [session.rs](../workbench/src/session.rs)，嵌入的运行时资源需纳入 [build.rs](../workbench/build.rs) 的宿主指纹。适配器源码会自动计入。

在仓库根目录运行 `cargo test --locked --manifest-path workbench/Cargo.toml`。单独使用隔离配置运行默认跳过的客户端专项测试，禁止使用工作中的项目窗口作为测试环境。
