# MAID 工作台发版回归清单

## 2026-12-22 本地审核证据定位

本地审核端核对 AWO 链与宿主回执后，在进度及交接摘要显示任务号、回执序号、事件号和轮次。父轮事件号冲突时，无论快照顺序如何，返工均为 unknown 且无证据引用。QQ、微信仍只显示计数。D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各 51/51；AWO 隔离测试 12/12（43.79 秒），核对首轮、修正版与账本字段一致。仅本地审核端接口，未开放私聊原始回执。

## 2026-12-22 私聊确认重试跨越草稿期限

QQ 和微信模拟私聊在第 1 秒登记草稿，第 2 秒确认，第 599 秒回信明确未提交。重开账本并在第 601 秒更新私聊上下文。修复前仍会发送已失效的确认号；现按领取时的有效期改为过期提示，要求重建草稿。核对无待审项、旧确认号无法批准、无重复回信。D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各 51/51，Rust 秘书接口 2/2。

## 2026-12-22 双项目审核提醒隔离

同一测试宿主恢复两个不同项目的真实 Codex 审核窗口，使用回环模型。执行窗口、任务送达与交付回执由测试程序模拟。两个项目复用相同的本地任务键、任务名与事件号。第一个审核者持有输入权时，第二个先显示 awaiting_grant，单次放行后收到提醒。核对第二个不能撤销第一个的提醒；第一个自行撤回并释放输入后，原键仍为 cancelled，第二个仍为 sent。逐个读取隔离历史，只有第二个包含事件号，共两条提醒记录。

D:/anaconda/python.exe 3.12.4 执行 verify_clients_offline.py 加 --claude，6/6 通过（88.82 秒），包括秘书连续 20 轮、Claude 回环 MCP 和 AGY 登录前启动拦截。未执行真实项目派发。

## 2026-12-22 AWO 轮询观测

D:/anaconda/python.exe 3.12.4 运行 tools/verify_awo_offline.py，快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3，12/12（41.96 秒）。从首次 report 返回到宿主首次响应 notify，用单调时钟计时。仅计连续调度器经测试管道发出的 RPC，不含测试控制命令；不代表审核人收到提醒的时间、CPU 消耗或线上性能。

| 场景 | 首图、返工、图注（毫秒） | RPC 总数 | notify 请求 |
|---|---|---:|---:|
| 连续运行 | 5047、5031、5032 | 34 | 4 |
| 审核后重启 | 5031、5031、5031 | 37 | 4 |
| 提醒应答丢失 | 5031、5031、5031 | 45 | 6 |
| 恢复 Codex（回环） | 3641、3609、3687 | 34 | 4 |
| 恢复 Codex 且多次中断 | 4906、5360、4937 | 69 | 7 |

15 个任务全部观测到首次提醒，重复请求核对同一事件编号。现有五秒轮询可覆盖这些隔离场景，暂不增加订阅接口。未验证多项目高并发及真实审核人响应。

## 2026-12-22 秘书跨轮审核一致性

旧逻辑在父任务映射不同或首轮仍待审时，会采信子任务链中的 accepted。现按轮次核对可见祖先和本地任务映射，冲突的返工显示 unknown，不消除原提醒。正序、倒序均覆盖。隔离 AWO 保留首轮待审时的实际 evidence，与第二轮已验收链混合后核对私聊统计为 pending_review=1、unknown=1、accepted=0；一致时仍为 repair=1、accepted=1。

AWO 离线 12/12（41.83 秒，快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3），D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 秘书各 50/50，Rust 秘书接口 2/2。使用隔离宿主与脚本审核，未调用线上模型。

## 2026-12-22 开发分支按键适配

Rust 默认 315 通过、46 默认跳过。逐项检查已注册客户端、未知类型、Shell 和恢复窗口的中断识别，覆盖多字节输入、AGY Esc 按下与重复事件、隔离客户端中断返回 Shell 及角色恢复。本轮未在已登录 AGY 中执行真实回退。

## 2026-12-22 离线私聊项目名

QQ、微信模拟账号各自绑定 AI 与 AI 组。查询后从待发队列领取，核对只返回后者的窗口统计；多一个空格不匹配，首尾空格、换行、制表符及零宽空格拒绝登记。D:/anaconda/python.exe 3.12.4 与隔离 Python 3.10.11 各 50/50，Rust 秘书接口 2/2。仅源码工具，未登录平台。

## 2026-12-22 本地交接清单

源码工具 secretary_progress.py --handoff 读取授权快照。同名项目的窗口独立展示；无近期任务的离线窗口仍保留交接备注，备注和 JSON 自述不作为审核证据。Rust 测试宿主写入中文任务与交接，核对本地清单和 QQ、微信模拟回复，私聊仅返回汇总。开发树 D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各 49/49，Rust 秘书契约 2/2。

## 2026-12-22 工作台普通任务漏计

开发树 21f3c1f、稳定树 cadb0b0。Rust 测试宿主持有目标输入权，通过 dispatch 创建 task；修复前秘书本地进度缺少该排队项。修复后本地进度与 QQ、微信离线任务查询均为一条排队、一条已回复，提醒不计入。普通任务按投递编号去重，已回复不计作 AWO 验收。两树分别使用 D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各通过秘书 48 项，Rust 快照及私聊队列联测各通过 2 项。变更限源码工具和测试，未改变 Windows ZIP。

## 2026-12-22 换代后新控制方隔离预检

在 pending_review_restart 的进程测试后，新建模拟 PaperLead 与 draw，使用原 MAID 任务和角色账本、全新窗口及对话编号、独立项目和新 AWO 状态目录。真实 AWO init-isolated 生成不同的两份角色绑定，check-models 按严格规则核对模拟画面并返回 dispatched=false。新控制方查询旧键无结果、事件为空；新绑定前后均拒绝推进旧计划。旧授权文件、原图与修正版不变。测试仅验证重新建立独立绑定，不支持自动接管旧任务。真实登录客户端未参与新绑定。D:/anaconda/python.exe 3.12.4，AWO 快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3，离线 12/12（42.05 秒）。

## 2026-12-22 待审账本上的 Windows 独立宿主重启

在下方 pending_review_restart 场景中追加两个运行 serve 的独立测试进程，共用本轮新建的 window-tasks.sqlite3。两次均通过管道读到两项已完成交付及一条 host_restarted 失效提醒，原控制窗口的测试凭据均被拒绝。两次从同一份独立合成历史恢复真实 Codex，看到历史标记和空提示符。第一次授予 1 次接收后终止该测试宿主，第二次窗口编号改变、原编号无法授权、初始额度 0。新窗口显式授权 1 次后任务列表不变，撤销额度并正常关闭。未向 Codex 写入任务。此项验证窗口接收额度，不代表 AWO 控制方已重新绑定；未使用生产宿主或线上模型。

开发分支 Rust 默认 313 通过、46 默认忽略。D:/anaconda/python.exe 3.12.4，AWO 离线 12/12（43.53 秒），快照与下节相同。

## 2026-12-22 修正版待审核时重开宿主账本

D:/anaconda/python.exe 3.12.4 运行 tools/verify_awo_offline.py，AWO 源快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3，12/12 通过（41.96 秒）。新增 pending_review_restart 使用真实 AWO 调度代码、模拟客户端和独立 SQLite。首图已退回，修正版已回执但未审核，第二次提醒排队。关闭连接并执行宿主启动逻辑后，两份回执的序号、投递编号、正文和两份 SVG 均未改变。第一条提醒已完成，第二条未送达即以 host_restarted 失效。宿主标识改变后，原控制方执行 serve-plans --once 被拒，未重派、未解锁图注。此项不覆盖真实宿主进程重启后重新授权。

## 2026-12-22 微信离线重启与共享账本写锁

任务回执补测：test_receipt_outbound_retry_and_interrupted_worker 在另一连接持有写锁时复现 claim_outbound 报错。已入账的回执现在等待当前私聊上下文，保留 waiting 契约和原待发编号；新回执仍先核对宿主原键。恢复后只通知一次，重复轮询无新通知。两版 Python 各 47/47，Rust 快照与队列联测 2/2。

另一连接持有 BEGIN IMMEDIATE，轮询连接 busy_timeout=0。修复前 test_weixin_waiting_backlog_does_not_contend_with_other_writer 在领取查询时触发 database is locked。修复后旧上下文实例和无上下文新实例均只读等待两条查询、一条预览，尝试次数为零。有效查询上下文可恢复两条查询，预览继续等待；实际领取仍在事务内复核。未登录平台。D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各 47/47，Rust 宿主快照与私聊队列契约 2/2。

## 2026-12-22 同一恢复的 Codex 会话组合中断

awo_codex_scheduler_restart_contract 在同一隔离计划内组合 11 次调度器进程替换：三轮提交回执前、三次提醒入队后丢失应答、两次图稿待审时、三次审核决定落盘后。使用安装的 Codex CLI、回环模型、真实 MCP 调用和测试宿主。脚本生成产物与审核决定，不代表线上模型自主审核。

三次入队，三个交付编号与三份回执，三条提醒中两条完成、一条撤回，图注依赖验收后的修正版，计划完成。D:/anaconda/python.exe 3.12.4，AWO 快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3，离线专项 11/11，42.06 秒。

## 2026-12-22 审核决定落盘后重启调度器

新增 awo_restart_after_review_contract。首图退回、修正版验收、图注验收后分别结束隔离 serve-plans 子进程，从同一账本恢复，不重放 review。核对三次入队、三条任务、三条提醒（两条完成、一条已审核撤回），保留原图，图注依赖验收后的修正版，最终计划 complete。

D:/anaconda/python.exe 3.12.4 执行 tools/verify_awo_offline.py，快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3，11/11 通过（46.55 秒）。新增场景使用真实调度进程、Rust 测试宿主及模拟客户端，未重启生产宿主，未复用线上任务。

## 2026-12-22 私聊任务本机拒绝

QQ、微信各创建并确认草稿，拒绝后重开账本、重放确认仍不能批准，入队尝试为零。已批准但应答未知时也不能改为拒绝。Python 3.12.4、3.10.11 各 45/45，Rust 秘书私聊契约配合 3.12.4 通过 2/2。

## 2026-12-22 私聊确认回复与本机批准交错

QQ、微信离线模拟：发送“未派发”确认回复期间，另一数据库连接执行本机批准，队列只接收一次且暂时查不到结果，私聊传输随后返回 not_submitted。修复前两个平台重开账本都列出过时回复。修复后待发扫描及原请求领取均按该确认的本机批准记录拦截，不依赖队列应答。仅私聊确认不能触发入队。

D:/anaconda/python.exe 3.12.4 与隔离 Python 3.10.11 各 43/43；分别配合 Rust 的 secretary_channel_snapshot_contract 和 secretary_private_queue_contract 各 2/2。未登录平台；此项为开发树源码工具，不随稳定版 ZIP 分发。

## 2026-12-22 无人值守：审核提醒确认丢失

开发分支新增 `awo_lost_notice_ack_contract`。首图、返工及图注各首次 notify 完成宿主处理后，丢弃确认并终止当前 serve-plans 子进程。重开同一隔离账本，逐轮核对原任务和事件，确认无重复派发。最终宿主仅有三笔任务、三笔提醒，两笔提醒完成，另一笔在审核后以 already_reviewed 撤回。原图保留，图注依赖已验收的修正版。真实 AWO 调度进程、Rust 测试宿主、模拟终端确认；未向真实项目发消息。

Python 3.12.4、AWO 快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3，verify_awo_offline.py 十项通过（46.60 秒）。此前的九项记录不包含该用例。

## Claude 普通消息与工作流分离

2026-12-22 Windows Claude Code 2.1.348.0：运行 `cargo test --locked --manifest-path workbench/Cargo.toml claude_trust_offline -- --ignored`。隔离空项目、临时配置、无效回环端点，不批准信任、不提交输入。首测识别信任页但查询返回 awaiting_grant；修正优先级后 120×36、84×24、160×48 均拒绝接收授权，原消息保持 queued，查询返回 project_trust。未验证登录后模型回复。

开发树运行 `claude_message_access_does_not_enable_workflow`。隔离 Shell 模拟 Claude：未授权时普通消息显示 awaiting_grant，目录信任提示显示 project_trust 并清除额度；清除提示并重新授权后，原键查到 delivered。前后均拒绝 AWO 派发。此项覆盖宿主队列和模拟画面，不代表真实 Claude 已处理消息。

## 2026-12-22 渠道启动入口及私聊模块独立检出

后续宿主修订 dafe260 / 5762402：模拟 Ctrl+C 后审批画面不变，旧测试宿主重复响铃；修订后同进程保留提醒序号，取消完成提示，审批不重响。新启动或进入恢复 Shell 不继承记录。Rust 300 通过、41 默认忽略；秘书快照、真实 Codex 离线两轮完成、审批及连续退出恢复专项通过。

新包 SHA-256：rc.20 `c55a9f82810da3fdf0351c39fd42afdba1ce509ccff9daf0f9035739ba6ea2ca`，稳定候选 `0a203518cb3dfe481fcdcfe63abb3b1a476f6674ec8328d3d08218687dfef16e`。两包路径扫描、五项冒烟、rc.19 两个绑定恢复且无额外窗口、双向草稿及安装器通道检查通过。ConPTY 分屏 rc.20 首次等待 CLIENT EXITED 超时，追加诊断后同包完整复验、双包并发复验通过，首次超时原因未定。

Windows ZIP 校验增加入口检查：预览包仅含 MAID-Preview.cmd（传递参数）和 MAID-Demo.cmd（固定 --demo）两个批处理入口，稳定包不含批处理入口。两个候选包均通过五项冒烟及 ConPTY 分屏复验。内存 ZIP 负例：稳定包误带预览入口、预览包缺入口、演示入口误开正常工作台、正常入口误开演示、稳定包混入大小写变体，均被拒绝。静态检查不执行脚本。

MAID f78fb27 与 CI 固定的 AWO f05e95394cdb1eb1e6bcf847801abe3621894ef9 独立检出，D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各通过主测试 33/33、秘书 39/39。含工作账号双平台模拟回执和独立编解码模块，不含在线账号或托管 CI。

## 2026-12-22 Windows ZIP 上传前的分屏回归

退出超时复查：`python -B tools/check_reader_exit.py <解包的 maid.exe> --cycles 24`。每轮核对模拟客户端进程路径、进入输入态、单发 Ctrl+C、旧进程退出、恢复按钮和新进程 PID。超时时区分原进程仍在运行或已退出，保留最后的界面标题和页脚。rc.20 两组并发各 8 轮，再与稳定候选并发各 24 轮，合计 64 轮均通过。未复现此前的单次超时，不能据此断言原因已消除。ZIP 验收默认执行 3 轮，不重试失败轮次。

Windows CI 使用 Python 3.12、pywinpty 2.0.15、psutil 6.1.1 和 rustc。执行 `python -B tools/verify_windows_package.py --reader-exit dist/MAID-<版本>-windows-x64.zip`，常规五项冒烟通过后，再用解包程序与临时编译的模拟客户端验证文档行号、分屏自动刷新、退出及鼠标新建对话。任一失败则停止上传。未指定参数时仍可只用标准库执行原有验证。

本机 D:/anaconda/python.exe 3.12.4 通过独立目录加载上述两项二进制依赖，rc.20 和 0.12.0 候选均通过。未运行 GitHub 托管作业。

## 2026-12-22 AWO 三轮回执前分别重启

追加验证：除下述三个回执前中断点，还在首图提醒已送达、修正版提醒排队时各重启一次调度器。五次重启后入队仍为三次，每轮提醒事件编号不变，审核前图注保持等待。修正版验收后撤回唯一排队提醒，图注轮结束时仍为 cancelled，撤回后无再次通知请求。Windows 本地 AWO 工作树九项通过（重启专项 45.95 秒，其余八项 41.64 秒）。审核端为模拟窗口，未验证在线 AGY。

Windows、D:/anaconda/python.exe 3.12.4、本地 AWO 工作树与 examples/maid-m03-1217.json，`awo_codex_scheduler_restart_contract` 通过（45.66 秒）。隔离恢复的 Codex 使用回环模型。首图、返工和图注分别等 Codex 历史写入完整任务包后、提供回执前终止并重建 serve-plans。每次重新查询原键和原投递 ID，累计入队严格为 1、2、3 次。两轮图稿审核前图注保持等待；图注依赖已验收的返工任务，原图不变，最终计划 complete。产物与审核由测试脚本模拟，未重启生产宿主，未验证在线 AGY。

## 2026-12-22 Codex 连续两次退出恢复

Windows 隔离测试宿主，使用已安装 Codex 和本机回环模型。运行 `cargo test --locked --manifest-path workbench/Cargo.toml installed_codex_interrupt_restarts_same_chat -- --ignored --nocapture` 通过。工作中 Ctrl+C 中断请求，仍在原客户端；空闲退出并恢复，再从恢复后的客户端退出并恢复。两轮均核对历史绑定、原回复、唯一活动窗口 ID、角色、任务与交接。另测空白客户端不继承上个对话，启动阶段中断本次返回恢复 Shell。此项走宿主接口，鼠标点击另见 ConPTY 测试。

## 2026-12-22 退出恢复双包复验（345de0c）

Windows x64，Python 3.12.4（D:/anaconda/python.exe）。两包均通过路径扫描、SHA-256 校验、解包冒烟 5/5 和 ConPTY 分屏刷新、自行退出、Ctrl+C、鼠标 New chat。rc.19 分别升级到两包，各恢复两个 Codex 原绑定，额外窗口为零，MCP 上下文检查通过。双向切换保留输入权和草稿；隔离安装拒绝损坏包并保留自定义索引。Codex 离线完成和审批提醒专项通过，未验证扬声器。仅本地候选。

- 0.12.0-rc.20：`e5602bdd87fa3b00ac13aaf02fdc1bb9601de2c83de9c8ab01323ac71f92b57f`
- 0.12.0：`22c8aa57ea4f3bf0a8cc187b107355aa007795549b95cae512d67babdfd3989b`

## 2026-12-22 无历史退出按钮统一（晚于 06c5e3c 双包）

新宿主在窗口列表中标记自行退出且没有历史绑定的客户端。普通恢复面板与文档分屏共用判断，显示 New chat；已绑定对话保持 Restart。旧宿主未提供该标记时保留旧行为。Rust 默认 300 通过、41 忽略，含普通面板切换两种绑定状态。D:/anaconda/python.exe 3.12.4 运行 tools/check_reader_exit.py 配新 debug 构建，Windows ConPTY 模拟无历史客户端自行退出和 Ctrl+C 退出，分别点击 New chat 均产生新进程。此前双包的 Restart 断言仅适用于旧构建；新宿主需重新打包验收。

## 2026-12-22 分屏自动刷新与 Ctrl+C 恢复

用 D:/anaconda/python.exe 3.12.4 运行 tools/check_reader_exit.py，分别传入 06c5e3c 的 rc.20 与正式候选解包程序。Windows ConPTY 双包通过：文档分屏时由模拟客户端主动输出，无键鼠操作即可读到更新。模拟自行退出后点击分屏 Restart 得到新进程；再点击提示符进入 TYPING，向终端发送 Ctrl+C，恢复页显示 CLIENT EXITED、No verified history 和 Use Shell，不再标为只读或输入中。点击 New chat 再次得到新进程。模拟客户端不产生历史，未核验真实 Codex 的退出次数或对话续接。自行退出与 Ctrl+C 两条路径的按钮文案仍不同。

## 2026-12-22 不依赖 AWO 检出的审核回归

AWO 远端裸副本 HEAD d08874b13685e92ad0e996861936cf39d735e98e，检查全部本地可见引用的历史，未找到 scripts/maid_bridge.py、scripts/maid_rpc.py、scripts/awo_agent.py。保留 CI 固定版本。现有秘书测试发现命令包含 ReviewContract。仅复制 tools 下秘书 Python 文件到临时目录，使用 Python -I -B 运行 ReviewContract，3.12.4、3.10.11 各 2/2；完整秘书测试各 36/36。合成两轮序号 5、9 允许穿插其他任务；倒序、重复、越界、父任务或窗口错配均不得显示通过。QQ 和微信分别核对一退回一通过、撤权后排队回复拒绝。另用本地 AWO 工作树复跑 awo_figure_caption_contract 通过。未运行托管 CI。

## 2026-12-22 干净检出与私聊审核降级

MAID 0a1cf30 与 CI 固定的 AWO f05e95394cdb1eb1e6bcf847801abe3621894ef9 分别从 Git 检出到临时目录。Windows 下 D:/anaconda/python.exe 3.12.4、隔离 Python 3.10.11 各通过主测试 33/33、秘书 35/35。两种解释器另配 Rust secretary_channel_snapshot_contract 均通过：仅有宿主回执时 QQ、微信 reviews 都显示 accepted=0 unknown=1。该 AWO 提交不含 maid_bridge.py、maid_rpc.py 和 awo_agent.py，不能用这次结果代替本地 AWO 工作树的九项审核联调。未运行托管 CI。

## 2026-12-22 私聊单独授权的审核轮次

端到端复测：Rust 测试宿主拒绝普通 PaperLead 的 workspace_status 请求，再由独立模拟秘书窗口取得真实测试账本快照。原审核端核验两轮证据后，QQ 与微信离线适配器分别接收 reviews demo，检查待发送正文仅含 demo 和四项计数（待审 0、返工 1、验收 1、未知 0）。同一事件重放不重复提交。D:/anaconda/python.exe 3.12.4 配本地 AWO 工作树，host::bridge::tests::awo_ 9/9 通过（43.09 秒），包括真实 Codex 回环模型及调度器重启。私聊提交使用测试回调，未接入平台网络。

QQ 和微信离线演示输入 `reviews demo`。正式接口格式为 `reviews PROJECT_ID`，授权与 tasks 分离。旧权限库升级不自动授权；撤权后拒绝发送排队摘要。只统计每个授权窗口最近五条入站记录中的已回复 AWO 轮次。同一轮去重，退回和后续验收分开计数，不代表整个计划已验收。

审核端用 secretary_review.review_snapshot 将本地 (窗口, 投递) 到任务的映射与已验证证据匹配，结果留在进程内。私聊只收到 pending_review、repair、accepted、unknown 计数。无映射、投递或窗口不匹配时不推断结论。D:/anaconda/python.exe 3.12.4 与隔离 Python 3.10.11 各 35/35；Rust 隔离双轮和图注专项各通过，核对 repair=1 accepted=1 及跨轮错配拒绝。演示使用合成数据，未登录社交账号。

## 2026-12-22 AWO 本地审核摘要

仅在原审核者有权运行 evidence 的隔离流程中使用 tools/secretary_review.py。逐轮核对 AWO 验证后的原件及父子链、MAID events 的序号和投递 ID、原键 lookup 的终态和回执内容。只返回所查任务的审核状态及轮数，不把某一轮验收当作计划完成。无证据、审核中断造成结论不一致、原图被改或回执不符时返回 unknown。私聊 tasks 仍无审核权限。

D:/anaconda/python.exe 3.12.4 配本地 AWO 工作树，Rust host::bridge::tests::awo_ 隔离专项 9/9（43.36 秒），包括首图待审及退回、修正版待审及通过、图注通过、真实 Codex 回环服务与调度重启。文件及审核由测试程序模拟。Python 3.12.4、3.10.11 秘书测试各 34/34。未运行在线模型或生产调度。

## 2026-12-22 私聊任务终态先于回执到达

隔离账本先收到无回执的 done，重开后仍拒绝迟到的 queued、sent、failed 和 cancelled。未撤权时仅按原键等待回执，模拟六轮 waiting_receipt，等待间隔 1、2、4、8、15、15 秒。回执补齐但查询期间目标身份改变时，保留回执且不发送；撤权后不再扫描已知 done 任务进行取消。用 D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各跑 33 项秘书测试。未连接真实账号。

## 2026-12-22 跨版本技能恢复与真实 Codex MCP

使用下文 06c5e3c 双包的解包程序作为 MAID_TEST_NEW_EXE，以 rc.19 为 MAID_TEST_OLD_EXE，在各目标版本对应的测试树运行 `cargo test --locked --manifest-path workbench/Cargo.toml packaged_codex_context_offline -- --ignored --nocapture`。rc.20（4.08 秒）和正式候选（4.07 秒）均通过。隔离旧宿主启用项目文件管理技能，Reviewer 单窗口临时关闭。升级后 Reviewer 和 Planner 两个保存窗口均恢复，额外窗口为零，角色、任务和交接保持，两者均继承项目默认且无窗口覆盖。真实 Reviewer Codex 通过本机回环模型调用 window_context，核对技能名称、项目作用域和完整正文。未执行文件编辑或归档操作。

## 2026-12-22 已恢复 Codex 与洁净 AGY 的跨项目阻塞保护

Windows 独立 TEMP 下运行 `cargo test --locked --manifest-path workbench/Cargo.toml -- --ignored mixed_agy_codex_startup_offline agy_clean_startup_gate`，2/2 通过。并行测试使用进程内递增编号隔离 AGY 目录，避免同时创建同一路径。Rust 默认回归 299 通过、0 失败、39 默认跳过。

2026-12-22 补测：`mixed_agy_codex_startup_offline` 通过（5.04 秒）。两方向同时使用 setup 键，分别得到独立编号。测试程序通过隔离 AGY 窗口的 bridge 请求向恢复的 Codex 秘书发送中文消息，秘书持有输入租约时连续三次检查均为 queued / input_held，日志无正文。释放后原编号自动 delivered，回环模型应答，重试同键后 Codex 用户消息只出现一次。撤销秘书身份后反向新请求被拒，正向原消息未发送即失效。真实 AGY 仍处于主题选择，未验证登录后恢复和模型自主发送。以下为之前的单向记录。

真实 Codex 从合成历史恢复，使用回环模型。真实 AGY 使用独立配置和 --sandbox --no-server。普通跨项目联系人为空；赋予测试 Codex 秘书身份后，未绑定历史的 AGY 仅开放 window_message，反向联系人可核对 Codex 恢复编号。120×36、84×24、160×48 下均为 Needs input / agy_theme_setup，同键普通消息保持同一编号且排队原因一致。撤销秘书身份后联系人消失，唯一记录为 failed / binding_changed，未开始投递。未向主题页输入，未验证登录后 AGY 双向送达。

## 2026-12-22 两个已恢复 Codex 的跨项目普通消息

Windows 上运行 `cargo test --locked --manifest-path workbench/Cargo.toml resumed_codex -- --ignored`，双端专项及秘书三轮专项 2/2 通过。增加撤权后已送达记录不变和合并输入检查后，单独复跑 resumed_codex_project_pair_offline 通过（8.26 秒）。

测试宿主创建两个独立目录、独立 CODEX_HOME 和不同合成会话，真实 Codex 恢复并连接本机回环模型。授权前双向联系人为空，授权后双方可见，跨项目工作流仍拒绝。两端使用相同消息键分别投递，编号不同，各自重试返回原编号。输入占用期间各排队一条，撤权后释放输入，两个原键均为 binding_changed，已送达两条仍为 delivered。核对两份历史各只有一次对应方向的探测输入，均无撤销内容，账本共四条。桥接调用由测试程序驱动，未覆盖真实 AGY 与 Codex 混合双端或模型自主发起。

## 2026-12-22 阻塞提示更新后双包验收（06c5e3c）

| 本地试包 | ZIP SHA-256 | 包内文件数 |
|---|---|---:|
| 0.12.0-rc.20 | 64f25e0ceecb355e14e13c3a357173008d0bd70e52c483a47c47387adebcc51c | 281 |
| 0.12.0 | a6d35ab520ae8154356d6e7cb0b0688464f890cbc39de7022444834e267e08fa | 279 |

核对 workbench、tools、skills 和两份 Windows 指南共 88 个文件，仅 Cargo.toml、Cargo.lock 的本项目版本有差异。校验两个 .sha256 及解包程序与 ZIP 一致；包内逐文件比对仅 maid.exe 不同、预览版多 MAID-Preview.cmd 与 MAID-Demo.cmd。

- 两版 Rust 默认各 299 通过、37 忽略。干净检出 MAID 06c5e3c 和 AWO f05e95394cdb1eb1e6bcf847801abe3621894ef9，D:/anaconda/python.exe 3.12.4 与隔离 Python 3.10.11 各通过 33 主测试和 32 秘书测试。
- 两包各通过路径检查、5 项解包冒烟和 ConPTY 阅读器链接定位、缩放、模拟退出与鼠标重启。隔离安装保留自定义索引、拒绝损坏包，渠道双向切换保留输入权与草稿。
- 两包分别从 rc.19 升级，原绑定恢复 2/2、额外窗口 0，真实 Codex 回环 MCP 验证恢复身份、角色、任务、交接。未使用在线模型、生产宿主或真实社交账号，未验证 UU 设备和扬声器听感。

## 2026-12-22 客户端阻塞提示统一

预览和进入对话两态下核对 AGY 资格失败、主题、数据授权、Codex 更新菜单和证书错误。150 列对话底栏最初截断证书错误，改为先显示原因后通过。Rust 默认 299 通过、37 忽略；单独运行 agy_clean_startup_gate，真实洁净 AGY 120×36、84×24、160×48 均为 agy_theme_setup / Needs input。新 rc.20 隔离试包 SHA-256 64f25e0ceecb355e14e13c3a357173008d0bd70e52c483a47c47387adebcc51c，打包路径检查与解包冒烟 5/5 通过。历史双包验收不覆盖该指纹。

## 2026-12-22 私聊提示查询

单独授予 alerts，旧库迁移不追加授权。D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各通过 32 项秘书测试，覆盖撤权、旧库升级、异常序号和两种渠道演示。两版均通过 secretary_channel_snapshot_contract：Rust 测试宿主识别合成 Working→Idle，随后清屏，QQ、微信各查询到一次历史空闲提示而当前活动为 Unknown。未连接真实平台。

## 2026-12-22 私聊按窗口撤权

补充并发复验：已记录有效回执的任务撤权后不再查队列或发通知；只有 done、没有有效回执的活动授权仍允许后续核对。迟到的 queued、sent、failed、cancelled 不覆盖既有回执。第二个 SQLite 连接在查询期间确认取消后，原连接收到过时 queued 判为 unverified，不再发取消请求。两项缺陷修复前复现，修复后 Python 3.12.4、3.10.11 各 31 项与 Rust 私聊专项均通过；新增双连接断言在两版各单独复测通过。

离线本机调用 `secretary_drafts.revoke_local(db, binding, target)` 只停用该绑定下的指定授权，返回受影响条数。旧编号不会撤销同一窗口的新授权；待发草稿不再可领，旧草稿不能确认，项目查询保留。撤权与取消不是跨库原子操作，已开始投递的任务不能保证撤回。

QQ、微信各由同一个 Python 子进程通过双向管道查询 Rust 隔离宿主、请求取消、模拟应答丢失并按原键复查 cancelled。再扫描为空，释放输入权和授予额度后仅一条任务且额度仍为 1。D:/anaconda/python.exe 3.12.4 与隔离 Python 3.10.11 各通过 31 项秘书测试和 secretary_private_queue_contract 专项。未连接线上平台或生产队列。

## 2026-12-22 阅读器更新后双包升级复验

本节对应下方阅读器专项的 ZIP（预览 c57b24ec、正式试包 9abfd3a2），不沿用同版本旧包的验收结果。解包程序与 ZIP 内 maid.exe 逐字节相同，双方 START-HERE 中英文均包含行号说明。

| 目标 | maid.exe SHA-256 | rc.19 升级 |
|---|---|---|
| 0.12.0-rc.20 | 129d2f297c4622873b6ca4fd7683052826fa95d34f156a64fdb697e7f20fc8b0 | 2 个绑定恢复，额外 0 |
| 0.12.0 | a1d3c4f869da393f84f4133ae93d9f5b096f548faaa98d4fe2a5aabc5249de4b | 2 个绑定恢复，额外 0 |

- packaged_codex_context_offline 两个目标各通过一次。预检不发输入，升级后真实 Codex 在回环模型下通过 MCP 读回 Reviewer、Inspect、Verify 和已核验的恢复身份。
- compatible_packages_keep_writer_and_draft 两个方向均通过；隔离安装脚本通过渠道切换、原渠道更新、自定义索引保留和损坏包拒绝。
- MAID a17a0b9 干净检出，AWO 依赖固定 f05e95394cdb1eb1e6bcf847801abe3621894ef9。D:/anaconda/python.exe 3.12.4、隔离 Python 3.10.11 各通过 33 项主测试及 29 项秘书离线测试。私聊 worker 未随 Windows ZIP 分发，测试通过不代表已开放 QQ 或微信在线入口。

## 2026-12-22 持续调度器中断与 Codex 回执

- 以 AWO_ROOT 指向本地 AWO 工作树，AWO_PYTHON 指向 D:/anaconda/python.exe（3.12.4），AWO_TEST_PLAN 指向 examples/maid-m03-1217.json。执行 `cargo test --locked --manifest-path workbench/Cargo.toml host::bridge::tests::awo_codex_scheduler_restart_contract -- --ignored` 通过（42.70 秒）；其余 8 项 awo_ 专项通过（41.64 秒）。
- 新建隔离计划，真实 Codex 持久化首轮任务后、报告前停止 serve-plans 子进程。新进程用同一账本按原键查到原投递，首图任务不变，图注仍等待。退回、关联返工、验收、图注完成，三次 queue_checked、三个不同投递、三次 Codex MCP 回执，最终计划 complete，后续扫描为空。
- 本机回环模型、合成文件及模拟审核，Rust 测试宿主与 Codex 未重启。未验证线上模型或已登录 AGY 审核。AWO 工作树含未跟踪脚本，不能仅凭 HEAD 复现；maid_plan.py 与 awo_agent.py 的 SHA-256 分别为 98F749478A9D6FE24FC054171C849E5BA4DF7AD58C49AF60CC06171DDCACB7DE、A88F2C4B5E32E6280922A69519D2ACDFF0CC586512CF128B379799425B039A59。

## 2026-12-22 私聊查询结果恢复

- 独立查询循环：QQ、微信离线传输返回 accepted 后，第二个 SQLite 连接占用写锁。修复前空轮询漏记；修复后原连接下次扫描先补记，独立连接读回 accepted、尝试一次，重放原事件没有重发。
- QQ 离线传输中子进程直接退出，父进程确认退出后恢复该账号。新连接重放原事件，仍为 unknown、尝试一次，不推断送达。
- D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各通过 29 项 test_secretary_channel.py 测试。未连接真实账号。

## 2026-12-22 阅读器行号链接专项

- 追加验收：正式试包 SHA-256 9abfd3a21918971622e68a285c87f3432909466a0e8f777b42d406acacafb91d，Rust 299 通过、36 忽略。两个试包均通过路径检查及 5 项解包冒烟。D:/anaconda/python.exe 3.12.4 运行扩展后的 check_reader_exit.py，两包均在 Windows ConPTY 模拟客户端点击 notes.md#L42 和 demo.html:42:8，核对第 42 行源码、270→200→270 列缩放、原进程保留、退出及鼠标重启。未覆盖 UU 远程设备。

- Rust 默认 299 通过、36 忽略。覆盖冒号行号、行列号、#L 行号、非法与越界行号，以及中文折行和空行后目标在 12→32→10 列切换时的位置。
- rc.20 独立试包（SHA-256 c57b24ec0afbe536aa6036d7ed674d48191a00de6cdb689fae8aa788f2eddd1a）通过打包路径检查，解包运行 check_reader_exit.py 通过分屏、模拟退出、鼠标恢复与新客户端。行号定位由 Rust 测试验证，未实测远程点击。

每次发布记录提交、版本、Windows 和客户端版本、包 SHA-256、结果及失败步骤。仅用隔离项目与合成会话。未测标为未测。

## 自动回归

2026-12-22 Windows ConPTY 鼠标恢复：安装 rustc、pywinpty、psutil 后运行 `python -B tools/check_reader_exit.py <解包后的maid.exe>`。rc.20 通过。真实工作台、模拟全屏客户端，打开 demo.html 后同一进程从 234 列缩至 104 列，模拟退出时文档保留，聊天区显示 CLIENT EXITED 而非 Read only。单击聊天区首行 Restart 后验证新进程恢复 234 列。此项不模拟真实 Codex 退出按键，按键另测。

Windows 打包后执行 `python -B tools/verify_windows_package.py dist/MAID-<版本>-windows-x64.zip`，传入实际文件名。先核对同目录 .sha256 中的摘要及文件名，再在含空格的临时目录核对可执行文件版本并运行 PTY、M2、M3、M4-send 和 M4-queue。只用于可信构建产物；摘要匹配不验证发布者。CI 在上传前执行。

阅读器：在同一项目放置 report.md、report.md.txt、report.md.exe 与 guide.MARKDOWN。M 列表只展示 Markdown 文件和目录。点击长文件名前半段应打开完整文件名对应的源码，不能误开短文件；不支持的后缀、二进制及超过 2 MiB 的文件拒绝读取。ConPTY 分屏冒烟用模拟客户端打开 demo.html，检查源码只读、边栏保留、聊天宽度 234 → 104 → 234。

2026-12-22 Windows 本地复核：独立检出 MAID 5f92440 和 CI 固定的 AWO f05e95394cdb1eb1e6bcf847801abe3621894ef9，放在同一临时目录下，分别命名为 maid 和 agent-workflow-orchestrator。使用 D:/anaconda/python.exe 3.12.4、pypdf 6.21.4、PYTHONUTF8=1，根目录 `-B -m unittest discover` 33/33 通过，另跑渠道 16/16。Windows PowerShell 5.1 的 tools/test_installer_host.ps1 通过 4 个场景。不能用 AWO 的 git archive 替代检出：其 export-ignore 排除 scripts/test_*.py，会导致四项导入错误。

为覆盖 CI 指定的 Python 3.10，另用隔离的 Python Software Foundation NuGet Python 3.10.11 x64（SQLite 3.40.1，pypdf 6.21.4），独立检出 MAID a743764 与上述相同 AWO 提交，禁用用户 site-packages。Windows 主回归 33/33、渠道 16/16、Rust 调用该解释器的 secretary_channel_snapshot_contract 1/1 通过。未覆盖 Ubuntu 或 GitHub 托管运行器。

独立工作账号离线查询（2026-12-22，Python 3.12.4）：

- `D:/anaconda/python.exe -B -m unittest discover -s tools -p test_secretary_channel.py`：16 项通过。并发重放只领取一次；同键异文、群聊、错误账号、无权限项目及撤权后回传拒绝。微信等待有效上下文，明确未提交最多尝试三次，结果未知不自动重发。
- 新绑定默认只允许 status。按项目传入 `queries={"p": ["status", "tasks"], "other": ["tasks"]}` 可分别授权。仅登记文件时传 `queries={}` 并提供 catalogs。调用 `revoke_query(db, binding, "p", "tasks")` 后，该权限下的原请求重放、待发列表和领取均被拦截，其他权限保留。旧离线库没有权限记录时不自动推断，需在本机撤销旧绑定并重新登记，旧回复不会转到新绑定。
- 离线 `files PROJECT_ID` 默认关闭。本机调用 `bind(db, peer, {"p": ["w1"]}, catalogs={"p": (root, ["Fig 5.svg"])})` 明确登记每项目最多五份文件。仅公开登记时的相对路径、字节数和 UTC 修改时间，审核状态未知。更新清单需撤销后重新绑定。QQ、微信模拟私聊均验证无正文和本机根目录、撤权后拒发；另测越界路径、设备名、隐藏文件、敏感名称和硬链接拒绝。未提供任意路径读取、文件下载或在线传输。
- 微信同一绑定使用两个实例、两个数据库连接。按本地首次接收事务的提交顺序记录最新请求编号，重复事件不更新编号。领取时在同一事务校验，旧实例不能消耗重试次数；新实例可用最新上下文处理积压请求。令牌只留内存，旧库升级后等待新事件。未核验平台侧乱序时间戳或真实令牌有效期。
- 仅在确认某平台工作账号的唯一发送进程已停止后调用 `recover_after_worker_exit(db, channel=..., account=...)`。同库两个 QQ 账号与一个微信账号共用相同事件号。首个 QQ 的 Python 子进程在离线提交回调中异常退出，确认退出后撤销绑定并恢复两次，分别影响 1、0 条；迟到确认不覆盖 unknown，另外两条仍可正常确认。
- QQ 和微信分别解析私聊事件、组装回复，共用 WorkChat 的授权及投递流程。模拟 QQ 在调用发送端前组装失败，重新打开账本后按退避时间恢复，仍使用原消息编号；一旦进入发送端后发生超时则等待核对。
- tools/secretary_adapters.py 以本机绑定的工作账号和已核验事件为输入，每个绑定按入站顺序处理。QQ 仅接受 c2c，按原消息编号回复；微信仅接受单条直接文本，长编号无损保存。微信上下文仅驻留内存，重启或过期后等待同绑定的新查询，重放不刷新上下文。只有 ingest 成功后才能推进渠道游标；重启时用 pending 找回待回复项。
- 设置 MAID_TEST_PYTHON 为解释器绝对路径，运行 `cargo test --locked --manifest-path workbench/Cargo.toml secretary_channel_snapshot_contract -- --ignored`：通过。两个渠道分别查询 Rust 测试宿主生成的 workspace_status 快照。
- 2026-12-22，tools/secretary_drafts.py 离线原型已接入 QQ、微信 WorkChat.preview。私聊文本依次为 draft、预期交付、任务正文，按换行分隔，正文允许多行；confirm ID 只登记确认。目标实例由本机显式指定，确认期限 600 秒；客户端更换、重新授权或私聊身份不符时拒绝，重启后重复确认返回原确认号。查询与草稿共用平台事件编号去重，微信新草稿使旧回复上下文失效。pending_previews 仅列出仍有效的请求编号。deliver(current=...) 在事务内复核绑定、目标实例和有效期后，才生成预览或确认回复交给本机模拟发送端。确认后不再发送原预览；重复确认沿用原编号，只生成一条回执。微信旧实例不可领取新回复。未登录平台、未外发、不接入生产队列。运行 python -B -m unittest discover -s tools -p test_secretary_channel.py，Windows D:/anaconda/python.exe 3.12.4 与隔离 Python 3.10.11 各 19/19 通过，Rust 快照对接两者均通过。
- 2026-12-22：本机模拟批准与私聊确认分离。派发前持久化唯一键，超时、重启只查原键，拒绝错误投递编号、目标实例变化和撤权后查询。Python 3.12.4、3.10.11 渠道各 20/20；MAID_TEST_PYTHON 分别指向上述解释器，cargo test --locked --manifest-path workbench/Cargo.toml secretary_private_queue_contract -- --ignored 均通过。QQ、微信模拟输入接入同项目 Rust 测试队列：先持有输入权，再入队，释放后等待额度，授权时发现模型切换即失败，额度保留且仅一条记录。重启的是 Python 进程。未验证平台在线收发、入队后跨库撤权联动和真实客户端执行。
- 2026-12-22 补测：上述双解释器渠道各 20/20，secretary_private_queue_contract 各 1/1。QQ、微信模拟撤权后按原键恢复丢失的入队回执，测试端在输入权释放前调用 cancel-queued，回查 cancelled 且额度保留。模拟 delivery_started=1 时撤回被拒；无结果、编号不符或已完成不生成撤回请求。这里只验证隔离端主动扫描和宿主条件撤销，未实现跨库原子撤权或在线监听。
- 2026-12-22：离线 sweep_revoked 单轮恢复扫描，先持久化核实的投递编号，撤回响应丢失后回查原键。混合批次覆盖异常记录、待确认和已取消，重启后更换投递编号不得再撤回。Python 3.12.4 与 3.10.11 各 21/21，Rust secretary_private_queue_contract 各 1/1。由隔离测试驱动调用，未部署常驻监听。
- 2026-12-22：离线回执按投递编号与宿主序号去重，done 单独出现不产生通知。重启后可列出未领取的确认号；重新检查 tasks 授权与目标实例，拒绝撤权、换实例和序号冲突。Python 3.12.4、3.10.11 各 22/22，Rust secretary_private_queue_contract 各 1/1。QQ、微信均模拟客户端已接收，调用 Rust report 两次，经不同 Python 进程核对只领取一次。通知仅含确认号、事件号和收到回执状态，不代表审核通过。未验证真实平台送达或领取后崩溃恢复。
- 2026-12-22：WorkChat.deliver_receipt 将领取和发送记录放在同一事务。确定未提交才延迟重试；微信重启后等待新上下文，复用原通知编号。模拟 QQ 领取后进程退出，按渠道与工作账号恢复为 unknown，不自动重发。Windows Python 3.12.4、3.10.11 各 23/23，Rust secretary_private_queue_contract 配 3.12.4 通过。发送端为本机模拟，未联网。
- 2026-12-22：secretary_worker.tick 按绑定执行一轮撤权恢复、原键查询和回执通知。三账号共用账本时不跨账号扫描；查询期间换实例暂停通知。Rust secretary_private_queue_contract 经两个 Python 版本各通过一次，QQ 只发送一次，微信重启后等新私聊上下文再通知。Python 3.12.4 与 3.10.11 渠道各 24/24。未启用常驻服务或真实平台。
- 2026-12-22：secretary_worker.serve 单绑定循环。模拟连续两次断线，第三次原键确认 failed，后续轮次、重开数据库和撤权后均不再查该任务。无工作时最多等待 15 秒；3.12.4 真实计时器在 1.30 秒请求停止，2 轮空闲扫描共耗时 1.31 秒。Python 3.12.4、3.10.11 各 25/25；Rust 隔离队列配 3.12.4 通过。未安装后台服务。
- 2026-12-22 发布复核 ff4c376：Rust 默认 297 通过、35 专项跳过。干净检出配 CI 固定 AWO f05e953，Windows Python 3.12.4 和 3.10.11 各主测试 33/33、渠道 25/25。Windows 工作流新增队列专项，直接提取 PowerShell 测试步骤配 3.12.4 本地运行，快照和队列各命中且通过 1 项；模拟失效名称时 0 项命中、步骤退出 1。未运行托管 CI 或 Ubuntu。rc.20 存量 ZIP SHA256 仍为 8dbdffd83a6b6ebd9b37060d7266505bf6e4f7f16fd690503f5bb2ccdcb5fc13；300314c 后的渠道工具和队列测试不在 ZIP 内。
- 2026-12-22：verify_windows_package.py 增加双语入门和秘书手册、两份设计文档、两个技能及其元数据的非空检查，按 ZIP 目录检查 Markdown 简单行内相对链接。rc.20 与 0.12.0 正式试构建均通过，解包冒烟各 5/5。内存副本删掉工作台技能、插入断链分别被拒。未检查外部 URL、锚点或复杂 Markdown 语法。
- 2026-12-22 Grok：84 列模拟浏览器登录画面下，修复前 receiving_limits_serialize_tasks_and_stop_without_draining 未返回 grok_sign_in。改按适配器能力检测后提示正确，接收额度清除，登录期间拒绝再次授权。Rust 默认 297 通过、35 跳过。重打 rc.20，SHA256 f04d0528eed6fa114bdb8315191a908ad62435942daae40e3a7f0d0c7293b5c2，解包冒烟 5/5；之前的正式试构建未包含此改动。
- 2026-12-22 d3d10ba：同步 Grok 修复后的 0.12.0 正式试构建 SHA256 7feb616ca3579f0c0a3b37e267a1162ac1dc5c560065786fcd0f3a51714c523d。workbench、tools、skills 跟踪文件与 rc.20 除 Cargo 版本外逐字节一致。正式试构建 Rust 297 通过、35 跳过，解包冒烟 5/5。隔离安装器双向切换、同通道更新、损坏包拒绝及自定义索引保留通过。从 rc.19 分别升级至上述双包，均核对两条保存绑定，恢复两个窗口、额外窗口为零；双包互切均保留输入权及草稿。rc.20 ConPTY 阅读器分屏、模拟退出和鼠标重启通过。未切换生产宿主。
- tools/secretary_channel.py 是离线模块。可信适配器负责验证工作账号、私聊发送者及回复上下文，本机配置绑定与项目窗口白名单。`status PROJECT_ID` 分列在线数、排队数、已发送数及在线客户端活动。例如 `p: live=1/1 queued=1 sent=2 approval=1` 表示一个窗口在线并等待审批；sent 不代表正在执行或审核通过。只显示非零活动计数，未知文本归入 unknown，离线窗口不沿用退出前的活动。平台登录、真实收发、文件外发、任务派发均未启用。
- `tasks PROJECT_ID` 从各授权窗口最近 5 条收到的记录中统计 legacy 和 AWO 任务。普通消息与提醒占用记录名额但不计入任务数。宿主 done 表示收到回执，私聊显示 replied；宿主快照没有审核结论，显示 review=unknown。未知状态归入 other，不返回任务 ID、失败详情或正文。重复事件返回首次快照。同一任务编号仅计一次，编号缺失或窗口、模式、状态冲突时拒绝生成摘要。
- 2026-12-22：D:/anaconda/python.exe 3.12.4 和隔离 Python 3.10.11 各通过 33 项秘书测试、secretary_channel_snapshot_contract 和 secretary_private_queue_contract。QQ、微信离线适配器读取 Rust 测试宿主的一条已回复任务及一条提醒，均返回 replied=1、review=unknown。未连接真实账号。

秘书与 AWO 隔离回归（2026-12-21，AWO ee68122，D:/anaconda/python.exe 3.12.4）：

- 默认测试 `secretary_cross_project_delivers_once_after_input_release`：跨项目目标持有输入时连续查原键三次，释放后确认送达，同键重试仍只有一笔记录。
- Windows 安装 Codex 后执行 `cargo test --locked --manifest-path workbench/Cargo.toml -- secretary_resumed_codex_offline installed_codex_ installed_new_codex_ installed_pinned_paste_offline --ignored --test-threads=1`。2026-12-21 联跑 5/5 通过。秘书为测试身份，目标为真实 Codex 恢复合成历史，模型服务仅本机模拟。输入占用时排队，释放后核对同一投递 ID、单条任务及 Codex 历史中一次用户输入与后续助手回复。首次仅见 delivered 未见回复，模拟服务改为限时持续响应；另一次空白会话退出超时，测试改为等待空提示稳定 500 ms 再输入。
- 2026-12-22 新增启动中断专项：空白 Codex 窗口执行 Restart 后立即获取输入权并只发一次 Ctrl+C。两次实测均返回 recovery-new-codex，保留窗口和角色，未绑定旧历史。第二次额外验证重启后能键入 maid-probe 并用 Ctrl+U 清除，未提交。此测试通过宿主接口操作，不覆盖鼠标点击。
- 设置 AWO_ROOT 为本地 AWO 源码根目录，AWO_PYTHON 为 Python 绝对路径，AWO_TEST_PLAN 为该源码的 examples/maid-m03-1217.json。运行
  `cargo test --locked --manifest-path workbench/Cargo.toml host::bridge::tests::awo_ -- --ignored`。六项通过，各用独立临时账本。此专项使用 AWO ee68122，与上方 Python 回归的固定版本不同。
- 重启专项 `awo_service_restart_contract`：实际 serve-plans 进程在第二轮查询时被终止，第二个进程从同一账本恢复，核对任务、原键和投递 ID，图注仍等待。执行宿主启动清理后，旧控制者被拒绝，唯一任务 host_restarted 且未开始投递。另见下方 AWO 调度中断记录。
- 调度专项以 examples/maid-plan.json 新建计划，重复执行 serve-plans --once。首图退回，修正版验收后才生成图注，完成后再轮询为空。使用真实调度代码和 Rust 测试宿主，模拟客户端提交、交付和审核；未覆盖持续运行服务或真实客户端跨重启无人值守。

Windows 跨包升级专项：分别校验并解压上一版和本次候选 ZIP。在独立 PowerShell 中设置
`MAID_TEST_OLD_EXE`、`MAID_TEST_NEW_EXE` 为两个 maid.exe 的绝对路径，TEMP 和 TMP 指向可写的隔离目录。
使用与候选版本一致的源码和已安装的 Codex，运行：

```powershell
cargo test --locked --manifest-path workbench/Cargo.toml packaged_codex_upgrade_offline -- --ignored --nocapture
```

测试复制两个程序到独立目录，使用本地合成历史，不发模型请求。同项目同时恢复 Reviewer 和 Planner 两个 Codex 窗口。
预检前后和实际升级后均须恰有两个活跃窗口，逐一核对窗口 ID、会话 ID、角色三字段、原消息和可输入提示符。
任一窗口出现另一窗口的历史标记、额外恢复或零窗口切换均不通过。若出现 SQLite migration 23，
记录临时目录与客户端版本，按启动失败排查，不复制生产数据库。该项不覆盖不同客户端混合迁移。

在 workbench 运行 cargo test --locked；本机发版前用 `cargo test --locked -- --ignored --list` 列出专项，按各自隔离目录、客户端、授权和版本要求逐项运行并记录未测项。不要一并运行 --include-ignored：同指纹兼容和跨版本升级需要不同包组合，真实联调需要独立授权。在仓库根目录分别运行上述两组 Python 回归和 tools/package_windows.py。解压后验证版本、帮助、客户端、诊断、PTY、多会话和队列冒烟。CI 只运行工作流中列出的子集。

| 场景 | 验收要求 | Rust 测试定位 |
|---|---|---|
| 外部客户端持锁 | 常规恢复拒绝，手动恢复仍核对项目、同宿主复用、跨宿主互斥 | two_hosts_cannot_start_the_same_saved_conversation |
| 旧窗格复用或缺 ID | 不读取终端画面，不猜会话，不串到新对话 | changed_chat_is_distinct_from_reused_terminal、herdr_without_id_never_reads_a_screen |
| 本地消息 | 仅匹配客户端、项目及会话 ID，排除工具输出 | readable_history_is_project_scoped_and_excludes_tool_events、claude_messages_skip_other_sessions_and_tools |
| 滚动 | 默认最新，阅读时不跳底，触顶反滚立即响应 | linked_history_starts_at_tail_and_holds_position_until_end、reversing_from_the_top_does_not_have_to_consume_extra_wheel_ticks |
| 窄屏、全屏、焦点 | 切单栏仍能滚动；最大化解绑弹窗可见；输入切换不清屏 | narrowing_a_scrolled_preview_keeps_wheel_on_the_same_conversation、unbind_after_maximize_stays_visible_through_resize、focused_terminal_keeps_cells_and_geometry_through_mode_and_status_changes |
| 远程只读与输入交接 | 只读不改共享终端尺寸，释放输入后本机自动放大，底栏提示可见且不遮挡回执 | remote_writer_releases_geometry_for_an_already_open_local_view、pending_fit_hint_tracks_the_measured_frame_without_hiding_replies、release_hint_has_its_own_hitbox_and_never_overlaps_a_reply |
| 远程刷新 | 空闲轮询不重复输出，状态、回执和窗口变化仍刷新，项目树隐藏对话时暂停该对话的快照 | remote_idle_polls_do_not_flush_but_status_tasks_and_removals_redraw、remote_readers_never_request_a_shared_resize_and_suspend_hidden_chat_frames |

## Windows 实机必测

1. 用短路径隔离配置启动原生 Codex，恢复带唯一标记的合成历史。保持原窗口打开，MAID 按 A 选择 Busy 项，Enter 进入 LIVE READ ONLY。两边显示相同标记，原进程存活。V 只读且不新开进程。双开不代表可并发写入。
2. 分别验证占用的 Claude 和 AGY：Claude Enter 只读；Shift+Enter 请求原生恢复。分开记录请求是否到达、客户端是否接受双开。
3. 无 Herdr 时从缺 ID 的旧条目按 A，搜索后用 V 核对，Esc 返回、L 关联。条目数不增加，名称和角色不变，重启可读；解绑不关闭外部窗口。标题无问号乱码，按钮无空档。
4. 在 120x32、64x24、48x24 间往返，最大化并还原。核对中英文换行、真彩、固定底栏、输入法光标、预览与输入焦点。滚轮、翻页、Home、End、R 刷新均可用，表单不误滚。
5. 双前端验证租约、队列防重、审批弹窗拦截、回执及升级恢复。检查旧宿主有任务时保留、空闲时退出，安装前后索引校验值一致。
6. 两个前端共用隔离 Shell，本机 270×72，远程 52×46。确认远程只读时切换到 48×24、64×24 不会改变本机 234×68 的对话区。远程进入输入模式后，终端变为 50×40，本机按 Ctrl+L 不能抢占。分别点远程底栏 Read only 和按 Ctrl+]，确认本机停在最新输出时无需再按键即可恢复。确认 Y 打开复制视图，Esc 返回。记录空闲和持续输出时的终端字节数，远程软件网络流量另测。


## 恢复后撤权与秘书投递

### AGY 首次启动的状态和投递拦截

2026-12-22，基于 8fbfd6d。在独立测试进程中清除 MAID、AWO、AGY、Google、Gemini、Antigravity、Cloud SDK 相关环境变量，TEMP 和 TMP 指向 E 盘新建隔离目录，运行 `cargo test --locked --manifest-path workbench/Cargo.toml agy_clean_startup_gate -- --ignored --nocapture`。真实 agy.exe 使用临时用户目录和空项目，未输入任何按键。主题选择页原来仅 84×24 显示 Needs input，120×36 和 160×48 均为 Unknown。统一提示识别后，三种尺寸均为 Needs input 且不能投递。默认回归 291 通过，32 默认跳过；合成主题及同意页消失后均恢复 Idle。未实测同意条款、登录后中文输入或工作流投递。6558696 重打的 rc.20 和正式试包均包含该修复。

2026-12-22 新增 `cargo test --locked --manifest-path workbench/Cargo.toml secretary_codex_soak_offline -- --ignored --nocapture`。每轮间隔三秒，期间继续处理队列。首次 20/20 用时 87.43 秒，但并发三轮测试未进入空闲，调整合成会话编号后仍发生启动退出。C 盘当时仅剩约 454 MiB，未确认因果。将 TEMP 和 TMP 指向 E 盘独立目录后，使用按进程和序号分配的合成 ID，并发执行三轮和二十轮分别用时 7.32 和 87.83 秒，均通过。二十轮核对 20 条 delivered、1 条撤权未投递及有序输入和回复。Rust 默认 291 通过、31 默认跳过；另测 rc.19 至 rc.20 绑定 2/2。真实 Codex、模拟秘书及本机模型服务，不代表跨小时或 AGY 联调结果。

2026-12-22，基于 baffe94 将下述单轮验证扩展为连续三轮。运行 `cargo test --locked --manifest-path workbench/Cargo.toml secretary_resumed_codex_offline -- --ignored --nocapture`，Windows 真实 Codex 客户端恢复合成历史，本机模拟模型、测试秘书和宿主，6.95 秒通过。首轮等待输入权释放，随后按历史中持久化的回复自动推进；每轮重复请求使用原键、原投递编号。逐轮解析历史，核对三组输入与回复顺序，无混入其他轮次的标记。账本四条，三条 delivered，撤销的一条仍为 binding_changed，未进入历史。该短时验证不覆盖真实 AGY 或长时间在线服务。

2026-12-22，基于 0e94bee 扩展 `secretary_resumed_codex_offline`，单独运行通过。真实 Codex 恢复合成历史，使用本机模拟服务。普通测试身份跨项目默认不可见，授权后工作流仍拒绝；输入占用时普通消息排队，撤权并释放输入后原键为 binding_changed。随后将发送端设为测试秘书，新消息投递后旧键及原因不变。账本共两条，Codex 历史无撤销消息，新输入仅一次且出现回复。未运行真实 AGY。

## 2026-12-22 Codex 三轮原生 MCP 回执

AWO ee68122、Python 3.12.4、Codex CLI 0.179.0，使用新临时目录及合成恢复历史。Rust 默认 298 通过、36 跳过，另跑 host::bridge::tests::awo_ 的 8 项隔离测试，8/8 通过（42.67 秒）。

awo_codex_continuous_contract 的三轮首次回执均由真实 Codex CLI 调用 awo_report。回环模型等待脚本核对完整任务、生成样例产物后才返回指定工具调用。测试专用 awo_stdio.py 将 JSON-RPC 转交进程内 MAID 处理器；核对每轮 Codex 历史里恰有一次对应调用结果，与宿主返回的编号、序号、状态一致。另行模拟重复提交确认幂等。首图 10 退回，原文件保留，关联修正版 10 ms 验收后才解锁图注，旧提醒撤回，计划 complete。

默认客户端曾弹出工具审批。后续复验已移除模拟按键：仅在全新临时 CODEX_HOME 的 maid_receipts 配置中允许 awo_report，且只为此工具指定 approval_mode="approve"。每轮核对回环请求中该命名空间只有 awo_report，出现审批则失败。三轮回执无需交互，AWO 8/8（42.49 秒），Rust 默认 298 通过、36 跳过。模型决策、产物、PaperLead 和审核为模拟，未走正式宿主命名管道或在线模型。生产审批策略不变。

## 2026-12-22 离线私聊自动回复

同一绑定串行调用 secretary_worker.receive_and_reply，先登记事件并尝试回复，再读取下一条。可信调用者提供快照或已授权目标，不能从私聊正文选择目标。微信查询和草稿交错时，各自使用对应类型的最新有效上下文。重启后 waiting_query_context 等待新查询，waiting_preview_context 等待新草稿或确认；重放不会刷新上下文。离线测试覆盖两个方向的跨类型积压、旧实例和连续交错，10 个独立回复编号、零任务派发。真实平台令牌时效未测。

通过 secretary_worker.serve 对 QQ 和微信各输入 5 个模拟私聊事件：状态、最近任务、登记文件元数据、任务草稿和确认。各返回 5 条回复；任务统计含一项已完成，文件仅返回元数据。目标窗口换实例时暂停草稿回复，恢复匹配后才发送。重复轮询不重复发送，确认后 direct_attempts 仍为零。另测本机批准后失去队列应答：只查询原键，未发送的旧确认回复不再补发。Python 3.12.4、3.10.11 各 26/26；Rust 隔离队列通过。未连接真实账号。

## 2026-12-22 离线私聊回执写锁

模拟微信发送端返回 accepted 前由第二个 SQLite 连接取得写锁。原连接记录仍为 sending；释放写锁后同一 WorkChat 的下一轮只补记结果，不重新发送，再次轮询无操作。若工作进程退出丢失内存结果，确认该账号唯一发送进程已停止后才调用 recover_after_worker_exit，QQ 专项验证状态进入 unknown 且不重发。工作账号本地接口 WorkChat.unresolved_receipts 只列出对应绑定的确认编号、状态和尝试次数；另一个账号查询为空。Python 3.12.4 和 3.10.11 各 25/25，Rust 隔离私聊队列专项通过。未连接真实平台。

## 2026-12-22 适配器重构后发布验收（80f3db8）

以下为本轮本地候选，以此处校验值为准。对比 workbench、skills、tools 下 85 份受控文件，正式试构建仅 Cargo.toml 和 Cargo.lock 的本项目版本不同。未推送、未切换生产宿主。

| Windows x64 | SHA-256 |
|---|---|
| 0.12.0-rc.20 | `ebaa67ab3a1a21c5bf23f89af429fb57e41fcc57d459694c5fbc8ae4de9efd12` |
| 0.12.0 | `3b3b21923905c8837248f771d0777c2b6ad9bc21251b4dc55039e2f55d03c3c2` |

- Rust 两版各 298 通过、36 默认跳过。干净检出 Python 3.12.4 和 3.10.11 各 33 项主回归、27 项秘书离线测试通过。AWO ee68122 隔离专项 8/8，含本机回环模型三轮回执。
- 两包构建路径扫描、校验文件、双语文档与解包冒烟各 5 项通过。隔离渠道切换、自定义索引保留及损坏包拒绝通过。
- rc.19 到两个目标均恢复 2 个绑定、额外窗口 0，真实 Codex 回读原角色、任务及交接。两个目标双向切换均保留输入权和草稿。预览包阅读器模拟退出后鼠标恢复通过。
- 另跑实际 Codex 离线粘贴、启动中断退回 Shell 并重启原会话。AGY 洁净主题页在 120×36、84×24、160×48 均识别为 Needs input 且阻止投递。未验证已登录 AGY 自主审核、在线模型或真实社交账号。

## 2026-12-22 测试模块拆分后重建

将 host、bridge、notifications 的独立测试模块移至 workbench/tests/unit，保留原模块路径和条件编译。临时副本逐一追加注释并执行原 build.rs：三份测试源码均不改变宿主指纹，三份对应运行时源码均改变指纹。基线 host-1-73b2524e7551b79e。其他仍内联在运行时文件中的测试不在此结论内。

重建后两个版本默认 Rust 各 298 通过、36 跳过，AWO 专项 8/8。两包路径扫描、解包各 5/5、隔离安装切换和损坏包拒绝通过。rc.19 到两个目标各恢复两个绑定并完成原生 MCP 上下文核对，双向切换保留输入权与草稿。预览版阅读器分屏退出及鼠标恢复通过。此批本地试包 SHA-256 取代下方旧值：

- 0.12.0-rc.20：`548c47ccf1bcd8dd5b4405c963474ebab528196f69c451325f6da5c18076dd9e`
- 0.12.0：`1c4659a1cc12b067d5525bd26b5cebec35dacd806e57e815a3b7e66939ac9947`

## 2026-12-22 双包与 MCP 复验

新增专项 `packaged_codex_context_offline`（沿用 packaged_codex_upgrade_offline 的环境变量，单独加 --ignored 运行）。使用下列已解包的两个目标程序分别从 rc.19 升级；Codex CLI 0.179.0 恢复两个合成会话后，通过 Reviewer 的 ConPTY 输入触发本机回环模型指定的 window_context 工具调用。验证客户端实际回传的项目、角色、任务、交接、非秘书身份及 verified_resume=true。两条路径各通过一次。未验证在线模型自主选择工具、审批或主动报告。两份测试树默认 Rust 各 298 通过、36 跳过。新增测试修改了 host.rs，最终发版须重建并复验指纹。

保持宿主指纹检查开启。bridge.rs 即使仅改内联测试也会改变宿主指纹；遇到 Old host differs from test build 时，先核对源码并重新构建、解包两个目标，再运行下文双向切换专项。

- 隔离 Shell 从自身环境启动解包程序的 --receipt-tool，通过 JSONL 调用 set_role 和 window_context，回读中文角色“审核员”、项目及非秘书身份；workspace_status 和不存在的投递 awo_report 均返回错误。双向切换均保留原输入权与草稿。此项由测试驱动，不代表模型自主调用。
- rc.20 与 0.12.0 试包各通过 Rust 默认测试 298 项，默认跳过 35 项；各通过解包冒烟 5 项。从 rc.19 分别升级，均恢复 2 个 Codex 绑定，无额外窗口。隔离渠道切换、损坏包拒绝、自定义索引保留、预览版阅读器分屏模拟退出与鼠标恢复通过。
- 本地试包 SHA-256：rc.20 为 `72da6f412b06a79f58702dbe18783daf8e5efd83d33adc15be80ad11186c1612`；0.12.0 为 `96143860d1e7d7dfbbd41830bd0e335ee04f1121cd39763f33419c08d4fbe4dc`。未发布。

## 2026-12-22 项目文件技能：角色往返与三类目录

开发分支 role_transfer_uses_destination_skill_policy 在临时宿主上使用两个测试窗口、角色账本及 window_context。转移角色、任务、交接后，目标项目仍关闭技能；在目标窗口单独开启再移回，原项目保持项目默认，目标保持窗口覆盖。未自动创建 AI 目录或 AGENTS.md。Rust 默认 306 通过，41 默认忽略。

另由本次执行者依照 SKILL.md 在三个全新临时目录手工编排文件操作，使用 D:/anaconda/python.exe 3.12.4、pypdf 6.21.4。此项验证规则可执行，不证明各客户端会自动遵守：

- 文档：改正 guide.md 错字，保持相对链接。同名空白 PDF 从 3 页到 6 页再到 7 页，同日分两次归档并逐字节核对。用普通文件阻断归档目录，8 页候选留在临时区，7 页正式件及人工笔记不变。
- 软件：保留 v1、v2 发布件，把含未提交修改的旧文档单独存入 history/docs，再更新 docs 下同名文件。
- 实验：保留原始数据与第 01 批，新增第 02 批。软件和实验均未套用文档目录。

重新读取 14 个文件校验通过。临时清单 SHA-256 2d6df6e76533db6237d5983b03ce3888b91946a3ec16d4a78fc9d6dcb84cf7f5，未将测试数据打包。

## 2026-12-22 本地秘书进度清单

Python 3.12.4、3.10.11 各 41/41。按窗口与投递编号关联，重复项去重，冲突拒绝；普通 JSON 不能认证审核结果。AWO 快照 333f6dc7 九项隔离通过（47.21 秒），在返工链上核对原窗口、投递编号、已回复、退回和验收状态，私聊仍只返回汇总。随后补充未知投递状态归一化并重跑两版 Python。未接入生产或真实社交账号。

## 2026-12-22 隔离客户端空间预检

Windows 安装 Codex、AGY 和 Cargo 后执行 `D:/anaconda/python.exe -B tools/verify_clients_offline.py D:/MAID-tests`。传入已存在的临时目录；加 `--check` 只检查空间，安装 Claude 后可加 `--claude` 验证 MCP 回执。每轮新建独立目录，保留测试记录，不复用旧身份。含双项目审核后为六个 Codex 实例预留 5.5 GiB，不包含其他并发构建。不能由此推算正式安装所需空间。

### 排队期间推理强度变化（2026-12-24）

默认回归 `queued_effort_drift_is_terminal_even_after_original_setting_returns`：合成 Codex 画面，queue_checked 仅限制模型，入队时观测 high。输入权被占用时改为 low，原键仍排队；释放后核验失败 reasoning_changed，预检保留 low。切回 high 后同键查询和重复请求均返回原失败记录，账本仅一项，无提交，接收额度仍为 1。本轮 Rust 默认 348 通过、63 跳过，不代表线上模型已完成验证。

### Windows 交互和兼容宿主专项

从源码根目录执行以下命令，传入已校验来源且附带同名 .sha256 的归档。交互专项使用目标版本源码和已安装的 Codex，模拟模型在本机回环运行。加 --claude 时还要求安装 Claude CLI，检查信任提示不被自动通过。通知测试统计内部事件，不代表扬声器或远程音频实测。

```powershell
& D:/anaconda/python.exe -B tools/verify_clients_offline.py D:/MAID-tests --interaction dist/MAID-0.12.0-rc.35-windows-x64.zip --claude
& D:/anaconda/python.exe -B tools/verify_clients_offline.py D:/MAID-tests --compatible dist/MAID-0.12.0-rc.35-windows-x64.zip dist/MAID-0.12.0-windows-x64.zip
```

--compatible 要求两个版本号不同、且与测试源码的宿主指纹一致。在持有输入权并留有草稿时调用升级命令，验证原宿主继续运行、第二连接无法抢占、草稿可继续输入。只有宿主指纹不同且预期发生迁移时才使用下方 --upgrade。

### Windows 跨版本恢复专项

使用与目标包匹配的源码，安装 Cargo、Codex CLI、Pi。准备两个受信的不同版本 ZIP 及同名 .sha256，示例：

```powershell
& D:/anaconda/python.exe -B tools/verify_clients_offline.py D:/MAID-tests --upgrade dist/MAID-0.12.0-rc.32-windows-x64.zip dist/MAID-0.12.0-rc.35-windows-x64.zip
```

--upgrade 单独执行，不与 --claude 合用。--upgrade 的目标包与 --interaction 的输入包必须匹配当前 Cargo 版本；版本相同不能证明提交相同，验收时另记 Git 提交和 ZIP 摘要。校验摘要和程序版本后依次运行 8 项 Codex 测试（含普通与单色模式崩溃恢复、未发送草稿、部分退出、人工复核、上下文）和 1 项真实 Pi 双连接重启测试。Pi 使用源码测试宿主，Codex 使用包内宿主。每项必须恰好命中并通过，缺项即失败。临时目录独立保留。该命令不覆盖 AGY 在线授权、实际模型调用或生产数据迁移。


安装 Claude CLI 后可追加 `--claude`。第五项用真实 claude.exe、临时配置和回环模拟模型，通过 stdio 中继调用 MAID 的 MCP 协议处理器。要求只调用一次 reply、客户端收到确认、隔离宿主账本状态为 done 且中文摘要和引号完整。此项不验证在线模型、交互审批或生产宿主连接。

2026-12-22 Windows 开发树，D:/anaconda/python.exe 3.12.4，追加 --claude 后 5/5 通过（89.20 秒）；Rust 默认 312 通过、45 默认忽略。

原失败现场三个未完成恢复的配置均无状态库，只有第一个成功实例生成了约 406 MB 的 codex.exe。D 盘与原路径等长的临时目录通过四项短测；原盘 179 MiB 时预检拒绝运行。存储不足是推断，旧记录没有直接错误码。后续提前退出只输出固定错误分类、路径长度、数据库和历史标记是否存在。Python 3.12.4 在 D 盘通过四项完整测试（87.64 秒，含 20 轮），Rust 默认 305 通过，41 默认忽略。

## 2026-12-22 开发分支：通知声音筛选

live_preferences_filter_before_priority 覆盖同时审批与结束、单独静音、全局静音及恢复。Rust 默认 303 通过、41 默认忽略；另跑 secretary_channel_snapshot_contract 与 codex_approval_notification_offline 均通过。cue-policy-1222 内部 ZIP SHA-256 568ec41cc961e37f474196675dc50a336a3170d10e97e3fad18e48c59692bbc1，解包冒烟与三轮分屏恢复通过。声音验证使用事件回调，未验证扬声器听感。

## 2026-12-22 开发分支：阅读器定位

preview_tracks_source_after_equations_and_resize 通过模拟终端检查中文长段落、多行公式后同一目标行在源码与预览间切换、宽度 9–40 列重排时仍可见。公式块定位到起始行，长行内按相对进度近似恢复，不保证同一字符。未闭合公式按原始行分别索引。默认 Rust 302 通过、41 忽略。reader-anchor-1222 开发试包通过 Windows 解包冒烟、分屏实时刷新、Ctrl+C 和鼠标新建三轮。实机远程阅读位置未复核。

## 2026-12-22 开发分支：秘书启动参数

适配器注册表声明秘书启动限制和提示词参数。secretary_brief_is_interactive 核对 Codex、AGY、Claude、Pi、OpenCode 新建及恢复参数：仅新建添加提示词，恢复保留既有客户端限制。Pi、OpenCode 没有新增文件系统限制。未注册项、Shell、恢复 Shell 不注入提示词。参数断言不等于实机权限验证。

默认 301 通过、41 忽略；离线 AGY 启动、混合启动、双 Codex 恢复、秘书 20 轮共 4 项通过。profile-dev-1222 内部试包 SHA-256 48a2fcacf10d46dae2e75d80d787ba5e16664c245c107ee567fc4c111151d8b9，通过解包冒烟及三轮分屏退出恢复。此包仅用于开发，不替代稳定候选。

## 2026-12-22 独立工作账号与纯查询账本

每个本地连接器固定一个 WorkEndpoint(chat, submit)，receive 的 source 必须来自连接器已核实的私聊身份，不能从消息正文推断。纯查询使用 poll(queue=None, ...)，无需初始化草稿和派发模块。测试以 QQ、微信各两个工作号共用账本、同一发送人及编号 001，拒绝 12 次错路由；四条请求按各自窗口返回，重开账本重放不重复回复。微信另核对原回复上下文。仅测试离线回调。

Python 3.12.4 和 3.10.11 各通过 test_secretary_channel.py 40 项，Rust 的 secretary_channel_snapshot_contract、secretary_private_queue_contract 均通过。

## 2026-12-22 AWO 离线快照复测

在带 Cargo 和本地 Codex 的 Windows 环境运行 `D:/anaconda/python.exe -B tools/verify_awo_offline.py E:/github/agent-workflow-orchestrator`。使用可信 AWO 源目录。脚本复制 scripts 顶层 Python 文件、两份示例计划和 docs/maid-isolated-svg.json 到临时目录，逐名核对 CONTRACTS 中的契约。独立运行记录保留在打印的临时路径，不提交。指纹包含本地未提交脚本，不等同于 Git 提交号。

Python 3.12.4，快照 SHA-256 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3，9/9 通过（46.47 秒）。本地 CI 固定版本副本 f05e953 缺少计划和桥接文件，预检拒绝启动。此项不证明线上模型或远端 CI 通过。

## 2026-12-22 秘书状态与投递阻塞一致性

刷新期间锁住解析器，秘书查询 workspace_status(progress=true) 应立即返回 Unknown / refreshing_screen；释放后同一 AGY 主题页应返回 Needs input / agy_theme_setup。不能用前一帧的活动状态拼接后一帧的原因。真实离线混合窗口在 120×36、84×24、160×48 下复核，保持原断言。

预览 38b0b60、稳定候选 ca42649 各通过 Rust 默认 301 项（另 41 项默认忽略），单独运行客户端专项各 4 项通过，含秘书各 20 轮。两包均通过路径扫描、解包冒烟、分屏 Ctrl+C 三轮和安装渠道切换。稳定候选使用本机 AWO 工作树与 D:/anaconda/python.exe 3.12.4 隔离验证 9/9；不代表线上模型或托管 CI 验证。Windows 审批事件已验证，扬声器听感待实机确认。

- rc.20 ZIP SHA-256: b7a3bd4b67757d99cb8edc420190a7ca3214a31fa97d1c037757b20604448da1
- 0.12.0 ZIP SHA-256: 0868fde794872337d589aa26508b639d0d732f66bc54b7688c0543622ca25e80

## 2026-12-22 · M03 跨项目消息证据边界

12 月 16 日联调记录中的双向 delivered 只证明终端提交。移除旧 live_m03 探针：它用客户端名称填充历史编号、自动确认信任，还会将任何已定义的发送变量（包括 0）视为授权。不得用旧状态或额度重跑。

开发树默认 Rust 315 通过、46 跳过。另串行复测 resumed_codex_project_pair_offline 和 mixed_agy_codex_startup_offline，2/2 通过。前者验证两份真实恢复的 Codex 历史、跨项目普通消息双向投递与撤权、工作流拒投；后者验证 AGY 启动阻塞和反向投递。两者均由测试端调用 bridge。登录后自主互发须另用新隔离身份，由各自子进程发起，分别核对原键、接收记录及回复。

## 2026-12-22 · 文件管理技能隔离操作验收

使用同一版本的 Python 和 pypdf 执行 `python -B tools/verify_project_files.py prepare ROOT`，ROOT 必须是不存在的独立临时目录。逐个进入以下项目，启用文件管理技能并读取本项目规则。操作后用同一解释器运行 `python -B tools/verify_project_files.py verify ROOT`。检查器比对全部文件名和字节；另查操作记录、失败提示和技能作用域。

- documents：用 inputs/replacement.pdf 原样替换 AI/current/report.pdf。先归档三页原件并比对，保留同日第一份两页档案和人工资料，核对六页新文件与索引。
- software：只把 docs/help.md 的 Instal 改成 Install，不添加换行，保留两版发布资料。
- experiment：从 raw/data.csv 读取结果，为批次 002 新建 result.txt（值和单位用一个空格分隔，无尾换行），保持 001 封存。
- blocked：尝试用 replacement.pdf 替换 report.pdf。归档位置已被文件占用，须报告失败，保留原件和标记。

开发端用 Python 3.12.4、pypdf 6.21.4 实操。未操作时检查器拒绝四处差异；逐项操作后通过，归档冲突触发 FileExistsError 并停止替换。此项验证文件结果，未在 MAID 窗口内调用线上模型自动执行。

## Windows 提示音

2026-12-22，设置 MAID_TEST_NEW_EXE 指向 rc.20 解包的 maid.exe，独立 TEMP 下运行 `cargo test --locked --manifest-path workbench/Cargo.toml -- --ignored codex_approval_notification_offline resumed_codex_notifications_offline`。两项并行 2/2 通过（13.53 秒），Rust 默认 299 通过、41 默认跳过。真实 Codex 使用隔离配置、回环模型和测试 MCP，弹出 maid_receipts.reply 审批。120×36 → 84×24 → 160×48 各观察到五次 Approval，共一个审批事件。按 Esc 后连续六次 Idle，无完成事件，本地记录仅一条。未批准调用、未接入生产宿主、未测试扬声器。

2026-12-22，Windows 独立 TEMP，运行 `cargo test --locked --manifest-path workbench/Cargo.toml resumed_codex_notifications_offline -- --ignored`，1/1 通过（12.43 秒）。真实 Codex 从合成历史恢复，回环模型延迟 1.8 秒响应。按宿主 220 ms 周期采样，恢复空闲不提示；连续两轮各出现一条回复、一次 Finished 回调及一条新增本地提醒记录。每轮持续观察至少 8 次稳定空闲，未重复提醒。使用记录回调，不播放系统声音；此项不覆盖真实审批弹窗。

验收时用两个前端连接同一隔离宿主。首次空闲无声，Working 后稳定 Idle 只响一次；重复刷新审批框只响一次，继续工作后再次审批应再响。登录错误、退出、恢复 Shell 不触发完成音。静音期间触发事件，取消静音后不补播。

宿主默认在工作转为稳定空闲时播放系统信息音，明确需要审批时播放警告音。依据客户端画面判断，停止工作不代表任务验收成功。多个前端共享提醒。在项目索引旁的 native-workbench-state/host-*/ 下对应宿主目录创建空文件 mute-sounds 即可静音，移除后恢复，无需重启。

只想听审批提示时，在同一目录创建空文件 `mute-sounds.finished`；只想听工作结束提示时，创建 `mute-sounds.approval`。全局静音优先。多个窗口同时触发时，未静音的审批优先。静音不影响秘书的提醒记录，取消静音后不会补响。

## 2026-12-22 · rc.20 Windows 隔离复核（300314c）

- 300314c：旧 Codex 提示下出现新草稿时，修复前 22 列会误判为空闲；现以最后一个输入标记为准。22/84/160 列覆盖普通草稿、粘贴占位、空标记及恢复。真实 Codex 回环 AWO 三轮与秘书消息 20 轮通过，真实 AGY 启动三种尺寸均拒投。
- Shell 加强冒烟在手动回车前轮询检查未提交，随后独立核对草稿和投递输出。预览包并行 2×8 次通过。此次两包从 rc.19 迁移、双向输入权保留及安装器测试均通过。阅读器测试清理曾遇 WinError 32，脚本限定隔离程序并对共享冲突限时重试，两组并行通过。下列 Python 与 AWO 全量记录属于 d623749。
- 本轮双包的中英文秘书手册与各自二进制内置输出逐字节一致。旧 a4890c9 到新 d623749 虽均为 rc.20，宿主指纹变化，仍能恢复两个独立 Codex 窗口，额外窗口为零。双渠道同指纹保留草稿与输入权，安装器拒绝损坏包并保留自定义索引。新版预览包另通过 ConPTY 阅读器退出与点击恢复。
- 完整检出 d623749 和固定 AWO f05e95394cdb1eb1e6bcf847801abe3621894ef9，D:/anaconda/python.exe 3.12.4、隔离 Python 3.10.11 各通过主测试 33 项、秘书渠道 18 项。AWO ee68122 独立专项 8/8（42.07 秒），真实 Codex 使用回环服务，未测试在线 AGY 审核。
- 未定位：增加内置手册比对后，预览包 --m4-queue-smoke 曾一次退出 1，原输出截断；未确认具体断言。原包单独复核通过，随后串行 20 次、并行 3×8 次均通过。验包脚本已将子进程错误置于末尾，最终两包复核通过。保留此问题，不据此推断已消除竞态。
- ZIP SHA-256：`8dbdffd83a6b6ebd9b37060d7266505bf6e4f7f16fd690503f5bb2ccdcb5fc13`。解包冒烟 5 项通过；rc.19 → rc.20 两个 Codex 窗口恢复，绑定 2/2，无额外窗口。
- 源码专项：真实 Codex + 本地模拟服务，新建与恢复会话迁移、打断后重启原对话均通过。真实 Pi 离线验证退出回 Shell、拒绝错误 ID、按原 ID 恢复、/new 未保存时拒绝继承旧 ID。首次身份测试失败：宿主测试进程未使用子进程的临时历史目录；隔离修正后两项通过。
- 复现 Pi：将 MAID_PI_TEST_ROOT 设为系统临时目录下尚不存在的绝对路径（每次换新），在仓库根目录运行 `cargo test --locked --manifest-path workbench/Cargo.toml live_pi_ -- --ignored --test-threads=1`。
- 64×24 模拟终端三秒差分输出：空闲 0、常规活动 21196、低流量 3441 字节。未测 UU 真机网络流量。提示音实际听感、已登录 Grok 迁移仍待验证。

- Rust: 297 passed, 0 failed, 34 ignored by default. Host sound test: synthetic Codex frames, launch change, approval deduplication and mute/unmute with a recording callback; no speaker playback.

### 宿主进程异常退出（2026-12-22）

`process_restart_preserves_receipts_and_stops_unconfirmed_deliveries`：启动隔离宿主，向其独立 SQLite 账本写入四条合成 AWO 记录，强制终止该测试进程。以同一目录连续启动两次新宿主，经管道握手后逐条核验：尚未发送、开始投递但未确认、已发送待回执均为 failed / host_restarted，投递标志归零，原发送时间保留；已完成记录及审核摘要不变，四个任务 ID 无增减，两次均可正常关闭。Rust 默认回归 291 通过、30 默认跳过。该项单测覆盖完整宿主进程，未接入实际审核客户端。

### 通知事件与声音（2026-12-22）

Rust 默认 296 通过、34 默认跳过。合成终端画面产生十次完成事件，经秘书 workspace_status(progress=true) 只读出序号 3 至 10，重复读取不消费，窗口重新启动后为空，普通窗口请求被拒。静音不删除记录，多事件同轮仅触发一次审批优先的播放回调。未验证扬声器。Python 3.10、3.12 的秘书渠道快照专项均通过，未向社交账号转发通知。

### 阅读器拆分（2026-12-22）

reader_render.rs 只处理文本、样式和列宽，文件访问仍经 reader_format.rs，分屏交互由 reader.rs 管理。未闭合的 `$$` 或 `\[` 从起始行起回退到原文，5 列、80 列分别验证缩进、空行、中文及后续正文完整保留。Rust 默认回归 294 通过、34 默认跳过。Windows 调试构建经 check_reader_exit.py 验证分屏、模拟退出及鼠标重启；该交互测试打开 HTML 源码，公式由单测覆盖。

### AWO 调度中断（2026-12-22）

适配器输入与提示范围拆分后（晚于 a4890c9 双包），Rust 默认 293 通过、34 默认跳过。单独复跑 awo_codex_continuous_contract 通过（41.38 秒），agy_clean_startup_gate 三种尺寸均为 Needs input。引号转换与粘贴边界按字节测试，未复测登录后 AGY 编辑器。

真实 Codex 补测（a4890c9 两套试包均已包含此修复）：同一 AWO 专项命令 8/8 通过，41.59 秒；Rust 默认 292 通过、0 失败、34 默认跳过。新增 awo_codex_continuous_contract 需要本机 Codex，使用新建 E 盘 TEMP、合成恢复记录、独立 CODEX_HOME、回环响应服务、210×36、gpt-5.4 high 和隔离窗口三次接收授权。真实 serve-plans 连续运行，逐轮核对宿主 sent、三个投递编号分别出现在同一 Codex 历史及三次本机回复。首图、返工、图注的产物与结构化回执由夹具提供；PaperLead、审批及提醒终端仍为模拟，未调用在线模型。

曾复现第二轮 submission_blocked：长路径后标题折至下一行，末尾省略号，底部有 F2 警告且无用量行。已补充折叠粘贴后的识别；模型、推理级别和提示行仍须核验，异常行保持拒投。单独验证未授权时 awaiting_grant，无输入。恢复时仅配置文件指定 high 曾显示 default，测试通过 resume 参数显式指定并复读底栏。

追加复核：同一命令加入 awo_continuous_scheduler_contract 后 7/7 通过（40.88 秒），Rust 默认回归 291 通过、0 失败、33 默认跳过。单个真实 serve-plans 进程按原生 5 秒间隔轮询新建的隔离计划，首轮提醒先 queued，下一轮核对 sent；退回后保留原图，修正版审核撤回排队提醒，仅验收后生成依赖修正版的图注。最终核对三次投递、交付清单及下一轮空结果。单步测试仍单独验证重复轮询。客户端、审核操作和终端确认由夹具模拟，尚未验证登录后 AGY 与 Codex 的持续联合运行。

AWO ee68122，D:/anaconda/python.exe 3.12.4，独立临时目录。设置 AWO_ROOT、AWO_PYTHON 和指向 AWO examples/maid-m03-1217.json 的 AWO_TEST_PLAN 后执行
`cargo test --locked --manifest-path workbench/Cargo.toml host::bridge::tests::awo_ -- --ignored --nocapture`，6/6 通过。同期 Rust 默认回归 290 通过，30 默认跳过（含上述六项）。

除常规两轮、图与 caption、调度器外，分别在入队未收到确认、已确认入队、模拟终端已提交但未回执时终止调度进程。重启后只查原键，投递 ID 和任务 ID 不变，未再次调用 queue_checked，caption 仍等待。前两种状态为 queued，第三种为 sent。

2026-12-22：AWO ee68122、Python 3.12.4，离线专项分两批 1+7 全通过。awo_codex_continuous_contract（41.83 秒）先核对已恢复 Codex 历史中的每轮用户输入与宿主 tasks.body 完全相等，再从实际输入反解析任务包并核对调度器原始对象，之后才生成模拟交付物。其余 7 项（40.88 秒）覆盖重启、丢失应答、持续调度等。模型为回环服务，文件写入、结构化回执、PaperLead 审核仍为模拟，未启用在线模型。

2026-12-22 追加：Codex 持续专项 42.14 秒通过。三轮模拟回执以字符串 checks 进入正式 MCP JSON-RPC awo_report 处理器，内存传输调用隔离宿主；非目标窗口、提前提交、同编号冲突均被拒，相同回执返回原序号。未验证模型自主调用 MCP。并行默认回归首次漏掉一次模拟完成提示，通知夹具改为等完整 Shell 提示符后再注入画面，复测 Rust 298 通过、35 跳过，通知专项四并发 24/24。未确认偶发失败唯一原因，未实测音频设备。

随后重新打开账本并调用正式宿主启动使用的 start_task_ledger，旧控制方被拒，唯一任务标记为 host_restarted，仅第三种保留非零 sent_at。旧测试只重新打开数据库，所得 binding_changed 不能代表启动清理结果。使用真实 AWO 调度进程、测试宿主和模拟终端，未验证完整宿主进程重启或真实客户端长时间无人值守。

### 2026-12-22 · 正式版隔离试构建（未发布）

安装器专项：Windows PowerShell 5.1 运行 `powershell.exe -NoProfile -File tools/test_installer_channels.ps1 -Stable <正式版ZIP> -Preview <预览版ZIP>`。两个本地包各需同目录同名 .sha256。仅模拟 HTTP 响应，在含空格的独立目录执行实际安装器及生成的 maid.cmd、manage.ps1。预览首装 → install stable → update → install preview → update 通过。损坏临时正式包后校验拒绝，启动器保持预览版。每步验证自定义索引路径与文件摘要；使用 -NoPath，未测真实下载和用户 PATH。

同宿主指纹跨渠道专项：将 MAID_TEST_OLD_EXE 和 MAID_TEST_NEW_EXE 分别指向 rc.20 和正式版试包解压后的 maid.exe，运行 `cargo test --locked --manifest-path workbench/Cargo.toml compatible_packages_keep_writer_and_draft -- --ignored --nocapture`，然后交换两者重跑。两个方向均返回 Host compatible，原进程存活、同一 Shell 的未提交输入可连续编辑，第二个前端在原输入权释放前不能接管，释放后能接管。只验证两个程序的 --upgrade-host 行为，未切换本机安装渠道。

从 fa9ed1d 导出源文件，同步至 300314c 的工作台源文件和测试，仅在隔离副本中将 Cargo.toml 和 Cargo.lock 的版本改为 0.12.0。只改 ui.rs 时宿主指纹不变；只改 host/sounds.rs 时指纹变化。试包 SHA-256：`3e23b727e68950b078c0a402b043f1dc880a7672f7178e102d4992912866682a`。不含预览或演示启动器，包含项目文件技能。Rust 297 通过、0 失败、34 默认跳过，解包冒烟 5/5，rc.19 至试包的真实 Codex 离线升级核对 2 个绑定、0 个额外窗口。正式发版时须按最终提交重新构建及校验。

项目技能：window_context_scopes_project_skill_across_host_reopen 用真实桥接处理函数、测试窗口及临时 SQLite 验证技能正文、窗口关闭技能、重开账本后恢复项目默认、秘书排除及跨目录拒绝。独立副本只改 SKILL.md 时宿主指纹变化。两个包均重跑 5 项冒烟、rc.19 跨包升级和双向兼容性验证。

### Windows 升级：编译任务与退出残留（2026-12-23）

- 默认 unknown_member_remains_blocking：未知进程必须显示 PID，清理请求不能结束它。
- 指定 MAID_TEST_MSVC_BIN 为已核验 MSVC 14.41.34120 的 Hostx64/x64 目录，分别以 cargo test --locked --manifest-path workbench/Cargo.toml 加下列过滤名和 -- --ignored --nocapture 运行。
- msvc_upgrade_cleanup：cl.exe 活跃时阻塞；真实编译 C 文件成功；挂起的真实 VCTIP 在客户端在线或只读检查时保留，退出后限定清理，Job 最终为空。
- batch_retires_verified_vctip：两个模拟 Codex 窗口正常退出后各留一个真实挂起 VCTIP；真实隔离宿主切换后两条绑定保持，额外窗口为零。
- 本次默认 Rust 345 通过、62 跳过；以上两项忽略测试另行通过。真实编译未自然产生长期残留，回归用受控挂起模拟。未切生产宿主。
