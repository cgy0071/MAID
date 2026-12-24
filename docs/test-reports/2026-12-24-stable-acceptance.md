# v0.12.0 Windows x64 发布前验收（未发布）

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

未替换生产程序。未确认 UU 真机操作、用户对本次构建的人工验收、真实账户无人值守 AWO 长时运行或线上分发。既有 rc.38 的普通 AGY 混合测试不能代替本包的同项测试；本包的 AGY 测试限上述秘书路径。发布前由用户复核。
