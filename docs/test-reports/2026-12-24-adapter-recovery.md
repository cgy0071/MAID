# 适配器重构后的 Windows 隔离回归

源码 d4dca14，D:/anaconda/python.exe 3.12.4。使用独立状态和本地服务，未切换生产宿主。以下测试针对当前源码的测试二进制，不是此前 ad5c023 归档的复验。

| 范围 | 首次结果 | 分套复测 |
| --- | --- | --- |
| Rust 默认 | 347 通过，63 忽略 | — |
| Pi 离线恢复 | 通过，Ctrl+D 返回 Shell，拒绝错误 ID，正确 ID 恢复，第二前端不能重复恢复 | — |
| 客户端 | 5/6，mixed_agy_codex_startup_offline 在 bridge.rs:1039 的排队原因比较失败 | 单项 120×36、84×24、160×48 均为 agy_theme_setup；整套 6/6，89.97 秒 |
| AWO 快照 | 11/12，awo_service_restart_contract 失败 | 12/12，41.85 秒 |

首次客户端和 AWO 套件执行时段重叠。输出截断，未留存首次断言两侧的值和 AWO 详细错误。未证明失败由负载引起，不能判定并行稳定。下次并行复测应在隔离目录分别保存完整输出，核对排队与查询时的阻塞原因、宿主重启阶段和超时点。

~~~powershell
cargo test --locked --manifest-path workbench/Cargo.toml --quiet -- --ignored --exact host::tests::live_pi_shell_restart
& D:/anaconda/python.exe -B -X utf8 tools/verify_clients_offline.py D:/MAID-tests --claude
& D:/anaconda/python.exe -B -X utf8 tools/verify_awo_offline.py E:/github/agent-workflow-orchestrator --awo-sha256 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3
~~~

秘书 20 轮测试使用恢复的 Codex 与隔离宿主夹具；AGY 启动检查停在初始化界面。未覆盖在线无人值守、真实 Grok/DSH 重启或 UU 真机操作。

## 并行复查与刷新期间的投递查询

两套命令同时启动，客户端 6/6（90.26 秒）、AWO 12/12（42.51 秒）。本机日志分别保存在 D:/MAID-tests/pair45e85d1-clD.log 和 D:/MAID-tests/pair45e85d1-awoD.log。此次未重现原失败，不能据此确定首次失败原因。

随后在 mixed_agy_codex_startup_offline 中主动持有解析器锁，模拟进度查询之后发生重绘。120×36、84×24、160×48 均观察到同一消息保持 queued，刷新中为 Unknown / refreshing_screen，释放锁后为 agy_theme_setup。只在刷新中限时两秒复查原键，任何其他原因不匹配仍立即失败。修改后专项通过（6.91 秒）。不调整生产投递、超时或授权。
