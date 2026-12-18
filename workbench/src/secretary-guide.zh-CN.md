# MAID 秘书管理手册

秘书负责跨项目协调、查询进度和汇报。可以只读查阅所有有权访问的目录，仅在秘书专用工作目录内创建或修改文件。涉及项目变更时联系对应负责人评估。用 secretary_note 提交 name 和 text，在工作目录保存 secretary-<name>.md。客户端计划模式本身不提供文件系统隔离。

汇报进展时用 workspace_status 并设置 progress=true。核对任务、交接说明、最近五条入站投递标识及 message_blocker。送达或收到回复都不足以证明验收通过。

## 退出后重启

Ctrl+C 交给客户端处理。如果客户端退出，原窗口打开项目 Shell，默认只读。已有历史绑定时点击 Restart 恢复对话。New chat 会开始新对话，保留角色、任务和交接备注。在 Shell 中输入过内容后，请先完成工作，输入 exit 再重启。宿主升级期间请保留已退出窗口。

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

新建 Codex 窗口若提示无法核验会话，先保存草稿并检查历史列表。MAID 会核对写入进程和所属项目。仍无法确认时，从客户端正常退出，再从 Resume 选择已保存的会话。不要删除锁文件。校验文件下载失败时可重新运行 `maid update`。

在 MAID 外新开 PowerShell。用 `maid --upgrade-host --check` 只读检查。保存草稿并释放输入后，可用 `maid --upgrade-host` 批量切换已绑定历史、空闲且输入框为空的 Codex、AGY 和支持恢复的 Grok。用 `maid --diagnose` 对照启动版本和宿主版本。预检发现阻塞时，默认保留所有窗口。若希望先退出已就绪的客户端，可运行 `maid --upgrade-host --stage-ready`。此操作要求运行中的宿主支持逐窗保存。rc.6 宿主需先按常规方式切换一次。已保存的窗口会暂时不可用，剩余窗口仍由旧宿主管理。处理剩余阻塞后再运行 `maid --upgrade-host` 恢复。不要删除已退出的条目。操作中状态改变可能导致部分窗口已退出。保留这些条目，核对剩余窗口再继续。旧版没有此命令时可按以下步骤操作。

升级后看到 Verified saved chat bindings，表示宿主已逐窗核对保存的对话编号，客户端仍可能等待登录或确认。如果提示无法比对编号，派发任务前请在 MAID 逐一核对已打开的对话，无需为此重复升级。

Pi 1.6：若 Ctrl+C 或 Ctrl+D 退出已保存的对话并进入恢复 Shell，先关闭同一对话的其他写入窗口，再选 Restart 并确认。New chat 只保留角色字段，不恢复消息。执行 /new 后请先在历史中核实新对话再退出。若旧升级计划尚未完成，用 maid --upgrade-host --check 查看所有 Wait 行。若已部分迁移，请先用原目标版本完成切换。

DSH v4 / Pi v3：Ctrl+] 仅释放输入权。升级前保存工作，按 A 核对历史，再从客户端内部退出。用 maid --upgrade-host --check 复查，切换后从历史恢复。Pi 1.6.0 无法核实外部写锁，请先关闭其他写入窗口，再按 Shift+Enter 恢复。DSH 需先解除原挂载。

1. 在 PowerShell 运行 `where.exe maid` 和 `maid --diagnose`，核对实际程序、项目索引、宿主提示和活跃会话数。同一版本号也可能对应不同构建。关掉工作台后，后台会话仍可运行。
2. 在持有输入的窗口按 Ctrl+] 释放输入。先保存未发送的草稿。回到只读或主页按 Alt+J 核对任务，按 Alt+I 查收回执。
3. 等待正在工作的客户端完成。对仍提示等待保存的窗口，确认历史已保存，再从客户端内部正常退出。Close 会移除窗口，可能失去自动恢复机会。没有历史记录的 Shell 需另存工作。
4. 用户要求切换时，可用 `maid --prepare-host-upgrade` 尝试安全退出旧宿主。若提示 Kept，说明切换未完成。不要强杀进程、清空队列或删除锁文件。重开工作台后用 `maid --diagnose` 复核提示是否消失，再核对项目、窗口和任务。

### 取消排队和升级互相阻塞

若出现 `Update the host before cancelling queued messages`，旧前端可能仅因构建不同就拦截取消。重新打开含修复的前端，按 Alt+J 核对目标和任务。用户决定撤回后再选 Remove。宿主只允许撤回目标匹配且尚未开始投递的排队消息。若已开始投递或宿主不支持取消，刷新状态并核对接收方，避免重复发送。

### 连续更新后出现 A different replacement host is already planned

先运行 maid --upgrade-host --check。rc.9 起的宿主允许未开始退出和恢复的计划切换到更高版本。旧宿主只能预检窗口，如遇冲突或已开始恢复，请先用原定版本执行 --upgrade-host，核对对话后再更新。

旧宿主已登记另一个升级目标。保留原安装与恢复记录，记录 `maid --diagnose` 输出和升级前的窗口清单。请维护者备份角色、任务、布局和会话恢复记录，核对原定构建与当前构建。不要直接编辑数据库或反复运行安装器。

本次处理时，维护者等各窗口空闲、输入框无草稿后逐个退出客户端，最后处理执行升级的对话。Codex 用 Ctrl+D 正常退出。AGY 在两次 Ctrl+D 后仍显示 Idle，改用 Ctrl+C，仅在出现再次按键退出的提示后才按第二次。Working 时 Ctrl+C 会中断工作。确认旧宿主退出、全部恢复记录与原会话身份匹配后，维护者将待恢复记录转交当前构建。

安装器提示宿主兼容时，可以继续使用现有对话。两个版本可能共用相同的宿主构建，因此后台进程仍可能显示旧版本号，无需重启。

重新运行 `maid --diagnose`，确认显示 `Host: compatible`，并逐项核对原窗口和任务。此次恢复了 12/12 个会话。若数量或身份不符，保留日志和备份，先查缺失项再重试。

## 消息卡在队列或一直等待回执

- queued 表示尚未确认送达。检查目标是否在线、输入框是否留有草稿、是否正在审批或登录，以及接收策略。Automatic 等待支持的客户端空闲，Manual 需手动允许，Disabled 暂停接收。允许后可能立即投递，避免重复发送。
- sent 表示已投递，尚未登记回执。先核对任务号和目标窗口。需要回执时，由接收方在对应会话内执行 `maid reply TASK_ID "结果摘要"`，将 TASK_ID 换成原任务号。
- 确认任务已完成但无需回执时，可在任务页选择 Stop waiting。它不会停止客户端。Remove 会移除排队任务。让用户决定是否放弃任务或回执。
- done 表示收到了回执，交付内容仍需核验。failed 时先查失败原因与目标执行情况，再决定是否重发。

## 找不到项目或对话

- 按 ? 核对项目索引。P 登记目录，N 新建对话。选中项目按 A 查看该目录的历史，/ 搜索，R 刷新，V 只读查看，Enter 恢复。
- Busy 时先检查其他终端、Herdr 或后台客户端。来源未知时不要猜测占用者。避免在两个窗口同时输入。Unbind 只解除关联。
- 只读时用滚轮或 PgUp/PgDn 查看历史。Enter 进入输入，输入时 Esc 交给客户端，Ctrl+] 回到只读，再按 Esc 返回项目。

## 审核已完成，又收到 AWO 提醒

按任务 ID 和审核事件核对 AWO 记录。若已通过或已退回，跳过旧提醒，返工按新任务 ID 跟踪。若仍待审核，提醒撤回也要继续审核。

already_reviewed 表示宿主已撤回尚未开始投递的提醒。notice_already_submitting 表示提醒可能仍会到达。notice_dismissal_unconfirmed 表示未能确认撤回，运行 maid --diagnose 核对宿主版本和连接。保留已有审核结论，无需重发任务。

## 新建对话无法设置角色

在 MAID 对话内向 maid bridge 的标准输入发送一行 UTF-8 JSON。用 {"op":"help"} 查看本窗口能力，用 {"op":"role"} 查看当前角色。用户要求设置角色时，用 {"op":"set_role","role":"设计文档负责人"} 初始化本窗口角色。已有角色或发生过交接时，使用 Alt+E 人工编辑。旧宿主若返回 unauthorized，可直接按 Alt+E 保存角色，无需关闭会话。
