# v0.12.0 Windows x64 发布前验收（未发布）

## 可直接构建的候选提交 77a22d4

本地分支 candidate/0.12.0-1af31e9 基于 1af31e9，仅将 workbench/Cargo.toml 和 Cargo.lock 两处版本改为 0.12.0。勿混用旧 release/v0.12.0（97632f8），后者缺少后续注册表和升级修复。新工作树使用独立 Cargo target 与 D:/anaconda/python.exe 3.12.4，直接运行 tools/package_windows.py，无需再拼接脚本或改写版本。产物与 rebuild-1d6e0ed 的 ZIP 逐字节相同（3,144,371 字节，SHA256 248f254389b31a77519e8405f7c101edbd9b58a44c046c2d89ad5f7ee9e028f6）。运行 tools/verify_windows_package.py --release-tag v0.12.0 dist/MAID-0.12.0-windows-x64.zip 通过。该参数只验证预期标签，不创建标签。

ZIP 不包含仓库安装脚本。新版缓存管理脚本刷新和渠道切换已用本地资产独立验证，未上线。候选提交未推送，未切换生产宿主。

## 同机重建对照（1d6e0ed，未发布）

初次重建与 e2618a9 候选包相比，279 个条目名称和顺序一致，除 maid.exe 外的 278 项内容相同；程序及 ZIP 时间戳有差异。改用 Cargo rustc 为 maid 二进制单独传递 /Brepro，并固定 ZIP 条目时间。

用 1d6e0ed 归档、上述打包脚本和 0.12.0 版本号，在同一台 Windows 机器的 rebuild-1d6e0ed、second-1d6e0ed 两个独立目录分别编译，未共用 target。两个 ZIP 逐字节相同，3,144,371 字节，SHA256 248f254389b31a77519e8405f7c101edbd9b58a44c046c2d89ad5f7ee9e028f6。verify_windows_package.py --reader-exit 通过，含三轮分屏退出。此项只证明当前工具链下的同机复现，不替代下方候选包的迁移验收。

### 重建包 248f2543 的迁移与交互补验

以同一 ZIP 和 Python 3.12.4 在隔离目录复测：Rust 默认 348 通过、63 忽略；本地安装渠道切换、拒绝降级和自定义索引保留通过。0.11.2 双 Codex 通过，rc.36 升级套件 9/9（含独立 Pi 测试）。两个源版本分别运行真实 AGY 混合与秘书迁移，共 4/4。日志 D:/MAID-tests/repro248f-{stable,rc36}.log。

交互首次在 Codex 中断专项失败，已显示本地 Shell。隔离原生历史中第二轮从 task_started 到 task_complete 仅 73 ms，并未中断。改用本地服务的慢请求后 --interaction --claude 6/6 通过，历史为 turn_aborted；另加原生事件强断言后单项通过（10.24 秒）。日志 repro248f-interaction.log、repro248f-slow.log。调整仅涉及测试，未改变真实 Ctrl+C 转发。交互测试使用源码测试宿主，部分 MCP 验证调用包内程序。未在真实 UU 或生产环境验证。

### 248f2543 的解压与文本校验

使用 D:/anaconda/python.exe 3.12.4 运行 tools/verify_windows_package.py，原包 SHA256 匹配，279 个条目未出现大小写或斜杠归一后重名，根 LICENSE、双语指南、随包文档及两套技能的 Markdown 和 YAML 通过 UTF-8 校验，五项宿主冒烟通过。另在内存中变更候选包样本，分别加入 MAID.EXE 与 maid.exe 重名、技能 YAML 非法 UTF-8、BOM、NUL、中文指南替换字符，五例均在解压前拒绝。未更改分发包。

### 发布标签与包版本交叉验证

修复工作流中 pip 参数末尾冒号导致的 YAML 解析错误。使用 D:/anaconda/python.exe 3.12.4 解析 workbench.yml，取出上传前的 PowerShell 步骤，在两个临时目录分别放入候选包 248f2543 和本地 rc.36 包及配套校验文件。设置 GITHUB_REF_TYPE=tag，分别传入 v0.12.0、v0.12.0-rc.36。两组同版本通过（含 --reader-exit），两组错配均在解压前报标签不符。该验证使用本机 Windows PowerShell，未运行 GitHub 托管环境或上传制品。分支仍为 rc.36，正式打标签前必须同步更新 Cargo.toml 和 Cargo.lock。

### 248f2543 的 UU 人工复核入口

用 D:/anaconda/python.exe -B tools/prepare_remote_trial.py ZIP 新目录 生成离线环境，需 rustc、同名 .sha256 和本地可信构建。此次目录 D:/MAID-tests/UU-0120-final。桌面打开 Try-MAID.cmd，按 ↓、N、→、Enter、Enter 新建模拟 Codex。只在 OFFLINE MOCK 中输入测试文字，15 分钟后模拟客户端自动退出。UU CMD 打开同目录 Try-UU.cmd，选原对话后 Type → Take over。Ctrl+] 回到只读，Y 进入复制，检查 Windows 剪贴板和手机同步。桌面 Enter、F6 接回。

在临时副本用 ConPTY 从桌面 160 列到远程 90/52 列再接回，PID 和草稿保持，模拟回车未生成 submitted.txt。普通自动化模式 --reader-exit 三轮复测通过。两脚本强制指定正常/低流量模式，未验证 UU 自动识别、真机剪贴板或实际网络流量。

## 适配器重构后候选包 e2618a9

从 e2618a982a432e1e838a5816833efdd4055a6f76 干净 Git 归档仅替换两处 Cargo 版本号，独立编译目录，D:/anaconda/python.exe 3.12.4。本地 D:/MAID-tests/stable-e2618a9/dist/MAID-0.12.0-windows-x64.zip，SHA256 ea67cddc295fc5de4f9eb29615ac09157133635d59d96ce1a113ae37bf3c6a77。

- Rust 默认 347 通过、63 忽略。Python 根目录 33、tools 56 通过。另跑秘书快照、私聊队列两项通过。
- 安装提示 12 项、预览选择与引导通过。以 rc.36 作为预览包进行本地渠道切换、损坏包拒绝和索引保留测试通过。
- Windows ZIP 验证含 --reader-exit 三轮、输入交接、中文草稿与窄屏点击通过。
- 0.11.2 双 Codex 升级通过；rc.36 的 --review-pane 套件 9/9，含彩色和单色各十轮崩溃恢复。Pi 为测试二进制独立退出恢复，非 ZIP 自动迁移。日志为 D:/MAID-tests/e2618a9--from-0112.log 和 e2618a9--review-pane.log。
- 新包分别以 0.11.2、rc.36 为源运行 packaged_mixed_upgrade_live 和 packaged_secretary_upgrade_live，四项全部通过。启动前核对两处已授权目录为空，四次使用独立宿主、原生 AGY 新历史及独立账本。0.11.2 秘书仅有配置时保留入口、显式关联；rc.36 秘书有绑定时验证恢复。生产诊断仍为 rc.36，12 live。
- 新入口 D:/MAID-tests/UU-e2618a9/Try-MAID.cmd 使用独立配置及离线模拟客户端。临时副本以 90×40 ConPTY 启动，直接匹配输出流未命中，改用 UTF-8 子进程读取渲染后的控制台，确认 OFFLINE MOCK 和 prompt。未验证真实 UU 触控或剪贴板同步，未发布。

### 交互与兼容宿主复核

使用 e2618a9 归档及上面的 0.12.0 ZIP，仅更新外部验证脚本，使交互和兼容检查各自使用全新编译目录。交互专项加 --claude 通过 6/6：批准与完成通知事件、秘书与恢复后的 Codex 通信、中断恢复、粘贴、Claude 信任提示。仅 MCP 专项需要解包的可执行文件，其余含测试宿主，未验证设备音频。

rc.36 与目标包指纹不同，--compatible 拒绝该组合（Old host differs from test build），实际迁移见上方。另从 e2618a9 仅改版本生成本地 0.12.0-rc.99.test 对照包，未分发。与 0.12.0 的兼容检查通过：宿主进程存活、原输入权保留、草稿可续写、释放后第二连接可接管。日志 D:/MAID-tests/e2618a9-fresh-interaction.log 和 e2618a9-same-host.log。

QQ / 微信私聊工作进程为源码中的离线工具，未装入 ZIP。后续 7729607、3474629 的轮询调整不改变候选包内程序。

## 早期候选包 ad5c023

2026-12-24，源码 ad5c023 的干净 Git 归档，仅将 workbench/Cargo.toml 和 Cargo.lock 中 MAID 的版本由 0.12.0-rc.36 改为 0.12.0。未改变分支版本。使用 D:/anaconda/python.exe 3.12.4。

MAID-0.12.0-windows-x64.zip SHA256：7b983c9fbc3869a09e171ec7713012202a73f3fc6dcca02d003d79eb6b7d07b6。以下结果仅对应此构建；后续代码或包变化需要复核。

| 验收 | 结果与边界 |
|---|---|
| 基础 | Rust 346 通过、63 默认跳过。Python 根目录 33、tools 55 通过。归档内 148 个 md、rs、py、toml、ps1、yml 文件 UTF-8 无 BOM。打包路径检查通过。 |
| 安装 | test_installer_host.ps1 提示 12 项、预览选择及引导通过。test_installer_channels.ps1 与 rc.36 模拟下载双向切换，通过拒绝自动降级、缺包、损坏包和索引保留检查。 |
| Windows | verify_windows_package.py --reader-exit 通过，含双终端输入接管、中文草稿、窄屏鼠标、分屏和三轮退出。 |
| 0.11.2 → 0.12.0 | --from-0112 双 Codex 原生 ID、角色、任务、交接与双管道结束通过。另跑 packaged_secretary_upgrade_live：模拟旧版仅留秘书配置，真实 AGY 新历史，停止入口不自动猜测；从目录按已知 ID 关联后恢复身份。 |
| rc.36 → 0.12.0 | --review-pane --upgrade 9/9，含中断、草稿、十次崩溃恢复、Pi 和窄屏审核重启。另跑 packaged_secretary_upgrade_live，验证已绑定的 AGY 秘书和两条隔离 Codex 历史同轮恢复。 |
| 私聊 | secretary_channel_snapshot_contract 和 secretary_private_queue_contract 两项通过；不连接 QQ 或微信。 |
| AWO | verify_awo_offline.py 12/12，快照 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3。含审核、回执、通知确认丢失与调度重启；五组各三次回报至通知耗时 3562–5062 ms。 |

## 同包补测

使用本页 SHA256 对应的目标包、D:/anaconda/python.exe 3.12.4、已信任且仍为空的混合测试目录。分别从 0.11.2、0.12.0-rc.36 运行 packaged_mixed_upgrade_live，各通过一次。每轮新建独立宿主、账本及真实 AGY 历史，另有两条合成 Codex 历史。核对三条绑定、角色、任务、交接、独立历史标记及空提示框。没有复用生产项目。

为人工测试准备本地独立入口 Try-MAID.cmd，使用本包可执行文件、独立索引和基于 reader_exit_fixture.rs 的 15 分钟离线输入回显程序，不发送模型请求。复制到临时目录以 90×40 ConPTY 启动脚本，验证出现 UU offline test，依次按 ↓、N、→、Enter、Enter，确认出现 OFFLINE MOCK 和 prompt。

真机复核：先在桌面打开模拟对话，点绿色 prompt 输入中文草稿，不按回车。在 UU 远程 CMD 再打开同一脚本，选中同一对话，点 Type 和 Take over，核对草稿和 PID。切换只读后用 Y 选行复制，区分 Windows 剪贴板和手机端同步。回到桌面复核宽度和颜色。在模拟对话输入状态按 Ctrl+C，核对无历史时提示新建而非恢复。

未替换生产程序。未确认 UU 真机操作、用户对本次构建的人工验收、真实账户无人值守 AWO 长时运行或线上分发。发布前由用户复核。
