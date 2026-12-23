# MAID 秘书管理手册

普通任务回执超时时，先在 Alt+J 核对原任务。Identical reply already recorded 表示同一摘要已保存，不要补发。A different reply is already recorded 表示摘要冲突，原记录保留，请核对后另发普通消息说明更正。不要在 MCP 调用后换命令行重试。

添加项目或设置秘书时若提示目录冲突，请选两个互不包含的目录。例如项目用 `D:\Work\Article`，秘书用 `D:\Work\Notes`，不要再把整个 `D:\Work` 注册为项目。若推荐目录位于项目中，选择“Other folder...”指定独立目录。无需删除笔记或项目索引。

设置页显示启动请求：Codex 请求只读沙箱，AGY 和 Claude 请求计划模式，其他客户端目前不附加限制参数。通过 window_context 查看 secretary_policy；configured_launch_flags 是配置值，不能证明当前进程已隔离。即使参数为空或手动重启了客户端，也只能在秘书工作目录内写入。普通窗口改名为 Secretary 不会获得秘书权限。

秘书负责跨项目协调、查询进度和汇报。可以只读查阅所有有权访问的目录，仅在秘书专用工作目录内创建或修改文件。涉及项目变更时联系对应负责人评估。用 secretary_note 提交 name 和 text，在工作目录保存 secretary-<name>.md。客户端计划模式本身不提供文件系统隔离。

汇报进展时用 workspace_status 并设置 progress=true。核对任务、交接说明、最近五条入站投递标识及 message_blocker。送达或收到回复都不足以证明验收通过。

每个窗口的 `progress.recent_alerts` 最多保留本次启动最近 8 条提示，按序号 `sequence` 从旧到新排列，`at_unix` 为 Unix 秒。静音只关闭声音。`approval` 表示曾出现审批请求，请核对当前画面；`finished` 只表示工作后恢复稳定空闲。窗口或宿主重启后记录清空。旧宿主缺少该字段时，不能据此判断没有待办。

## 退出后重启

客户端响应 Ctrl+C 退出后，界面显示 CLIENT EXITED。点击 Restart 恢复已绑定对话，或点击 New chat 开始新对话并保留角色、任务和交接备注。按 R 执行当前显示的操作。需要命令行时选 Use Shell（若可用），完成工作后输入 `exit` 再重启。Close 会移除窗口。宿主升级期间请保留已退出窗口。

文档分屏中对话显示不全时，按 Esc 返回对话。本机全屏客户端可适应分屏尺寸，远程只读端在本地折行。HTML 只显示源码。遇到宿主握手超时，先用 `maid --diagnose` 核对宿主，再检查原任务状态，避免重复投递。

在刚进入的恢复 Shell 中，已绑定 Codex 的窗口把首条命令 `codex resume` 作为恢复原对话的快捷方式，跳过选择器。也可指定原 ID。Claude 和 AGY 分别使用 `claude --resume <原ID>` 和 `agy --conversation <原ID>`。其他 ID、切换目录后启动或已在 Shell 里运行的客户端不会自动接管。若标题仍显示 Shell，先保存工作并退出内层客户端，再在 Shell 输入 `exit`，点击 Restart。确认标题恢复为客户端并释放输入权后再派发。

## 查看工作区

可以直接问秘书“哪些窗口有任务积压，哪些窗口正在占用输入权？”秘书可在自身会话的 PowerShell 中执行

```powershell
'{"op":"help"}' | maid bridge
'{"op":"workspace_status"}' | maid bridge
```

先看 `management` 是否列出 `workspace_status`。只有工作台指定的秘书能查询当前宿主。把普通窗口改名为秘书不会获得权限。若接口不可用，用 `where.exe maid` 和 `maid --diagnose` 核对入口。查询失败不代表工作区为空。

置顶秘书可跨项目联系在线 Codex、AGY 和 Claude Code 窗口。用 contacts 核对目标，用原键 lookup 查询投递结果。普通消息不授予工作流权限。

AGY 输入框上方如有报错，请先保存草稿并处理提示，按 Ctrl+] 释放输入权后重新预检。Unknown 不代表空闲。

### 连接 MAID

MAID 启动 Codex、Claude Code、AGY 或 DSH 时自动提供 maid_receipts MCP 服务。AGY 每个会话使用独立临时目录，Claude Code 通过启动参数加载。按客户端提示完成信任确认后，可在 AGY 或 Claude Code 中用 /mcp 检查连接。请让助手调用 window_context 核对项目、角色和启用的技能，按当前窗口返回的能力范围操作。

如果 MCP 不可用，可在托管窗口内使用 maid bridge 或运行 maid msg contacts。发送已获授权的普通消息时，可用 `maid msg send "Reviewer" --key review-01 --body-file note.txt --wait 30`，文件采用 UTF-8 编码，每条新消息使用唯一键。等待超时后用 `maid msg lookup review-01` 查询。送达不代表任务完成。联系人角色重名时，通过 bridge 指定准确身份。

按目录和角色汇报宿主版本、运行中的窗口、输入权占用和各窗口收到的排队中或已投递任务数。输入权占用无法说明具体是谁在打字，状态未知也不能判断为空闲。用 Alt+J 核对任务，Alt+I 查看回执。查询不会改变窗口或任务。

遇到问题时，先说明已核实的状态，再给出下一步和成功标志。无法读取其他窗口时，明确说明缺少哪些信息。排查时仅查看必要的状态，不转述私人对话。

## 显示 Exited，无法继续输入

客户端已经退出，最后一屏输出可能仍然可见。请在项目树选择下一个窗口。旧版工作台若仍停在对话区，先按 Ctrl+]，再按 Esc。升级期间保留该条目，点 Close 会移除它。切换完成后，未自动重开的已保存对话可从 Resume 恢复。

## 更新后仍显示 Update ready

启动结果待核实的窗口会跳过批量恢复和 Retry failed。Enter 或 Lazy 模式下切换面板不会自动启动它。核实后选中原窗口，按 R 或点击 Restart。

若显示 Host stopped during launch，说明宿主在启动客户端时中断，无法确认是否已成功打开。先检查原客户端及 `maid --recovery`，确认没有同一对话的活动副本后再单独重试。对于中断的任务，先按原任务键核对结果，不要自动重发。

若部分客户端已退出，重试时 Saved 表示已登记、等待切换后恢复；Ready 表示仍在运行、可退出。只处理 Wait 项。不要为 Saved 窗口另开副本。切换后的恢复总数包括 Saved 和 Ready。

Ready 只表示预检当时可切换。若出现 no longer has an empty prompt 或 prompt changed after preflight，打开所列窗口，等启动问候或任务完成，处理审批并保存草稿。确认空闲后重新执行 `maid --upgrade-host --check`，不要连续强制退出。

无色模式（NO_COLOR）下，Codex 的空输入框可能没有横线。旧宿主可能因此一直等待退出，即使新前端已安装。先用 `maid --upgrade-host --check` 定位窗口。确认原生历史已绑定、没有任务或草稿后，在该 Codex 内执行 `/exit`，再从外部终端重新预检。不要用 Close chat 或强杀进程。

新建 Codex 窗口若提示无法核验会话，先保存草稿并检查历史列表。MAID 会核对写入进程和所属项目。仍无法确认时，从客户端正常退出，再从 Resume 选择已保存的会话。不要删除锁文件。校验文件下载失败时可重新运行 `maid update`。

恢复失败时，打开 MAID，在外部终端运行 `maid --recovery`。核对项目和角色，输入行号单独重试，或按 F 重试符合条件的失败项。未绑定历史时，请通过 History / Relink 核对原会话，切勿猜测身份。超过 128 MiB 的历史可能无法预览，仍可尝试原生恢复。Herdr 不可用时，Codex 和 AGY 仍需通过原生身份与占用检查。

升级遇阻时，在外部终端运行 `maid --upgrade-host --manage`。O 打开工作台；普通启动会优先使用同一安装和索引下匹配活跃宿主的旧前端。L 加行号选择核实过的历史，S 加行号仅保留入口，输入 KEEP 确认。两者均不会代为退出或自动启动；保存工作、从客户端内部正常退出后再预检。已有有效绑定优先。C 退出检查，不撤销已确认的保留记录或已经开始的旧版迁移。

在 MAID 外新开 PowerShell。用 `maid --upgrade-host --check` 只读检查。保存草稿并释放输入后，可用 `maid --upgrade-host` 批量切换已绑定历史、空闲且输入框为空的 Codex、AGY 和支持恢复的 Grok。用 `maid --diagnose` 对照启动版本和宿主版本。预检发现阻塞时，默认保留所有窗口。若希望先退出已就绪的客户端，可运行 `maid --upgrade-host --stage-ready`。此操作要求运行中的宿主支持逐窗保存。rc.6 宿主需先按常规方式切换一次。已保存的窗口会暂时不可用，剩余窗口仍由旧宿主管理。处理剩余阻塞后再运行 `maid --upgrade-host` 恢复。不要删除已退出的条目。操作中状态改变可能导致部分窗口已退出。保留这些条目，核对剩余窗口再继续。旧版没有此命令时可按以下步骤操作。

升级后看到 Verified saved chat bindings，表示宿主已逐窗核对保存的对话编号，客户端仍可能等待登录或确认。如果提示无法比对编号，派发任务前请在 MAID 逐一核对已打开的对话，无需为此重复升级。

Grok 显示 Needs input 且提示浏览器登录时，请在对应窗口完成登录，再检查 Receiving 和原任务状态。不要转发登录码或重新派发已发送的任务。

Pi 1.6：若 Ctrl+C 或 Ctrl+D 退出已保存的对话并进入恢复 Shell，先关闭同一对话的其他写入窗口，再选 Restart 并确认。New chat 只保留角色字段，不恢复消息。执行 /new 后请先在历史中核实新对话再退出。若旧升级计划尚未完成，用 maid --upgrade-host --check 查看所有 Wait 行。若已部分迁移，请先用原目标版本完成切换。

DSH 0.19：先完成账号配置，或用 /provider、/auth 检查模型服务，再允许接收。Pi 提示无可用模型时检查 /login；若提示 model_not_found，用 /model 切换到可用模型。重试前先查队列，不要重复派发。若 DSH 提示占用，先关闭原写入窗口，再在历史页按 R 刷新。MAID 会忽略已确认退出的 Windows 进程，不修改挂载文件。不要手动删除该文件。

平时重启 DSH：先保存工作，确认客户端空闲、输入框没有草稿，按 Ctrl+D 并按提示确认退出。在恢复 Shell 中选 Restart。升级期间退出后可能保持停止状态，以便切换宿主。已预留迁移的窗口须等切换完成后再重启。

maid --clients 显示已安装版本的能力。Resume 表示可以从历史恢复，Host upgrade 表示运行中的窗口如何交接。Claude 需要在升级待处理时保存工作并从客户端内部退出。切换后先检查原窗口是否已经恢复，避免重复打开。实际宿主版本和当前阻塞项以 maid --diagnose 和 maid --upgrade-host --check 为准。

升级目标暂停时，先执行 maid --upgrade-host --check。输入权占用时按 Ctrl+] 释放输入，再复查。若已开始交接，先完成提示中指定版本的升级。Close 会移除窗口，请勿用它释放输入或保存待迁移的对话。

DSH v4 / Pi v3：Ctrl+] 仅释放输入权。升级前保存工作，按 A 核对历史，再从客户端内部退出。用 maid --upgrade-host --check 复查，升级已待处理时，在空闲 DSH 中按 Ctrl+D 并按客户端提示确认退出。若宿主核实了原挂载、正常退出及末行恢复命令，新宿主会尝试重开原窗口。切换后先检查窗口，仅对未恢复的对话使用历史。Pi 1.6.0 无法核实外部写锁，请先关闭其他写入窗口，再按 Shift+Enter 恢复。DSH 需先解除原挂载。

1. 在 PowerShell 运行 `where.exe maid` 和 `maid --diagnose`，核对实际程序、项目索引、宿主提示和活跃会话数。同一版本号也可能对应不同构建。关掉工作台后，后台会话仍可运行。
2. 在持有输入的窗口按 Ctrl+] 释放输入。先保存未发送的草稿。回到只读或主页按 Alt+J 核对任务，按 Alt+I 查收回执。
3. 等待正在工作的客户端完成。对仍提示等待保存的窗口，确认历史已保存，再从客户端内部正常退出。Close 会移除窗口，可能失去自动恢复机会。没有历史记录的 Shell 需另存工作。
4. 用户要求切换时，可用 `maid --prepare-host-upgrade` 尝试安全退出旧宿主。若提示 Kept，说明切换未完成。不要强杀进程、清空队列或删除锁文件。重开工作台后用 `maid --diagnose` 复核提示是否消失，再核对项目、窗口和任务。

### 取消排队和升级互相阻塞

若出现 `Update the host before cancelling queued messages`，旧前端可能仅因构建不同就拦截取消。重新打开含修复的前端，按 Alt+J 核对目标和任务。用户决定撤回后再选 Remove。宿主只允许撤回目标匹配且尚未开始投递的排队消息。若已开始投递或宿主不支持取消，刷新状态并核对接收方，避免重复发送。

### 连续更新后出现 A different replacement host is already planned

安装器显示“Upgrade target paused”时，保存草稿并按 Ctrl+] 释放输入权。在 MAID 外先用当前版本执行 --upgrade-host --check。若冲突仍在，再按提示用原计划版本做只读检查。只使用同一安装目录且项目索引一致的程序。重复安装不会清除已开始的交接。

先运行 maid --upgrade-host --check。rc.9 起的宿主允许未开始退出和恢复的计划切换到更高版本。旧宿主只能预检窗口，如遇冲突或已开始恢复，请先用原定版本执行 --upgrade-host，核对对话后再更新。

旧宿主已登记另一个升级目标。保留原安装与恢复记录，记录 `maid --diagnose` 输出和升级前的窗口清单。请维护者备份角色、任务、布局和会话恢复记录，核对原定构建与当前构建。不要直接编辑数据库或反复运行安装器。

本次处理时，维护者等各窗口空闲、输入框无草稿后逐个退出客户端，最后处理执行升级的对话。Codex 用 Ctrl+D 正常退出。AGY 在两次 Ctrl+D 后仍显示 Idle，改用 Ctrl+C，仅在出现再次按键退出的提示后才按第二次。Working 时 Ctrl+C 会中断工作。确认旧宿主退出、全部恢复记录与原会话身份匹配后，维护者将待恢复记录转交当前构建。

安装器提示宿主兼容时，可以继续使用现有对话。两个版本可能共用相同的宿主构建，因此后台进程仍可能显示旧版本号，无需重启。

重新运行 `maid --diagnose`，确认显示 `Host: compatible`，并逐项核对原窗口和任务。此次恢复了 12/12 个会话。若数量或身份不符，保留日志和备份，先查缺失项再重试。

## AGY 资格检查失败

出现 `eligibility check failed` 时，即使已回到 `>` 且有历史编号，也不能确认服务可用。先检查客户端的网络和登录状态，保留原登记。在原窗口核实上一条是否送达，避免重复派发。目录信任提示需单独核实路径，不要为消除提示而扩大授权。

## 消息卡在队列或一直等待回执

若排队原因是 `project_trust`，先请用户在客户端核对目录。处理后用原键查询；若显示 `awaiting_grant`，再由接收方允许接收。不要重复发送。

- 普通消息排队时，用原键 lookup。若 target_activity 为 Idle 而 reason 为 input_held，客户端空闲但有人持有输入权。refreshing_screen 表示稍后再查；binding_changed 表示需要重新核对联系人和身份，此时不显示活动。checked_at 是本次查询时间，不是投递时间。不要换键重发。
- queued 表示尚未确认送达。检查目标是否在线、输入框是否留有草稿、是否正在审批或登录，以及接收策略。Automatic 等待支持的客户端空闲，Manual 需手动允许，Disabled 暂停接收。允许后可能立即投递，避免重复发送。
- sent 表示已投递，尚未登记回执。先核对任务号和目标窗口。需要回执时，由接收方在对应会话内执行 `maid reply TASK_ID "结果摘要"`，将 TASK_ID 换成原任务号。
- 确认任务已完成但无需回执时，可在任务页选择 Stop waiting。它不会停止客户端。Remove 会移除排队任务。让用户决定是否放弃任务或回执。
- done 表示收到了回执，交付内容仍需核验。failed 时先查失败原因与目标执行情况，再决定是否重发。

## 找不到项目或对话

- 按 ? 核对项目索引。P 登记目录，N 新建对话。选中项目按 A 查看该目录的历史，/ 搜索，R 刷新，V 只读查看，Enter 恢复。
- Busy 时先检查其他终端、Herdr 或后台客户端。来源未知时不要猜测占用者。避免在两个窗口同时输入。Unbind 只解除关联。
- 只读时用滚轮或 PgUp/PgDn 查看历史。Enter 进入输入，输入时 Esc 交给客户端，Ctrl+] 回到只读，再按 Esc 返回项目。

## 远程如何接管输入

在对话只读页按 Enter 或点底栏 Enter Type。若另一个 MAID 窗口占用输入，点 Take over 或按 F6。原窗口会切回只读，客户端中的草稿保持原样，请先检查再发送。若占用已变化，按 Enter 重新检查。旧宿主不支持接管时，仍需在原窗口按 Ctrl+] 释放输入。

## 远程使用后，本机对话仍缩在小窗口里

1. 找出该对话处于 LIVE TYPING 的窗口。Idle 只表示客户端空闲，窗口仍可能持有输入权。在该窗口保存草稿，按 Ctrl+] 或点底栏的 Read only。返回 Projects 也会释放输入权。保留原对话。
2. 将本机预览或只读对话切到前台，回到最新输出。工作台会自动重试。需要时按 Ctrl+L 重绘并重试。只读窗口不会抢走其他窗口的输入权。不要为调整尺寸关闭对话、重启宿主或清理锁。
3. 从首页按 ? 查看 Remote mode。自动模式识别 UU 远程 CMD、SSH 和 Windows 远程桌面。如识别有误，按 R 或点底栏，在远程窗口选 On，在本机选 Off。远程只读窗口会自行折行。更新界面后，已经打开的旧前端需重新进入才能使用新功能。
4. 如果无法拖选，在只读对话中按 Y，用方向键和空格选行，A 全选当前屏幕，C 复制到 Windows 剪贴板，Esc 返回。手机粘贴需要远程客户端支持剪贴板同步。

## 审核已完成，又收到 AWO 提醒

按任务 ID 和审核事件核对 AWO 记录。若已通过或已退回，跳过旧提醒，返工按新任务 ID 跟踪。若仍待审核，提醒撤回也要继续审核。

already_reviewed 表示宿主已撤回尚未开始投递的提醒。notice_already_submitting 表示提醒可能仍会到达。notice_dismissal_unconfirmed 表示未能确认撤回，运行 maid --diagnose 核对宿主版本和连接。保留已有审核结论，无需重发任务。

## 新建对话无法设置角色

在 MAID 对话内向 maid bridge 的标准输入发送一行 UTF-8 JSON。用 {"op":"help"} 查看本窗口能力，用 {"op":"role"} 查看当前角色。用户要求设置角色时，用 {"op":"set_role","role":"设计文档负责人"} 初始化本窗口角色。已有角色或发生过交接时，使用 Alt+E 人工编辑。旧宿主若返回 unauthorized，可直接按 Alt+E 保存角色，无需关闭会话。


## 秘书配置保存或迁移失败

看到“Secretary started. Settings not saved”时，秘书已启动，请继续使用现有窗口，勿重复创建。检查磁盘空间、写权限和文件占用。原配置仍保留在磁盘上。

用 `maid --diagnose` 和 `maid --recovery` 核对工作区和恢复状态。secretary.json 损坏时，其他固定历史仍可导入。若 upgrade-keep.sqlite3 无法读取，迁移会暂停以保留原窗口身份。不要删除该库或猜测绑定。请由用户在宿主停止后备份工作区，从已核实的备份还原受影响的文件，下次启动宿主后再核对。

## Windows 提示音

宿主默认在工作转为稳定空闲时播放系统信息音，明确需要审批时播放警告音。依据客户端画面判断，停止工作不代表任务验收成功。多个前端共享提醒。在项目索引旁的 native-workbench-state/host-*/ 下对应宿主目录创建空文件 mute-sounds 即可静音，移除后恢复，无需重启。

只想听审批提示时，在同一目录创建空文件 `mute-sounds.finished`；只想听工作结束提示时，创建 `mute-sounds.approval`。全局静音优先。多个窗口同时触发时，未静音的审批优先。静音不影响秘书的提醒记录，取消静音后不会补响。
