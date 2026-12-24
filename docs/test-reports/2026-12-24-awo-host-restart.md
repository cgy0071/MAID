# AWO 离线中断恢复：Windows 宿主进程 · 2026-12-24

MAID 基线 40c89b8，仅扩展测试。D:/anaconda/python.exe 3.12.4，独立 Cargo 目标目录。执行：

~~~powershell
& D:/anaconda/python.exe -B -X utf8 tools/verify_awo_offline.py E:/github/agent-workflow-orchestrator --awo-sha256 333f6dc7aff4981be0f70e4b332adafb1f5748dfd2374c2301c5bbbdabe8b6c3
~~~

12/12 通过，42.09 秒。排队、入队确认丢失、已发送但未收到回执三种场景，AWO 两次服务周期只产生一份派发，按同一任务核对。原测试只重开账本，现与待审核场景共用以下进程检查：

1. 在首次中断点保存原任务键和精确 sent_at，释放夹具数据库连接。启动独立 MAID 测试宿主，复用本轮隔离账本。任务唯一，状态 failed / host_restarted，提交标志清零，原键和发送时间不变。只有等待回执场景已发送。
2. 在该宿主恢复独立的本地 Codex 合成历史，授予一次接收额度，强制结束测试宿主并重启。窗口 ID 保留、停止且额度为零；再次恢复后旧控制身份被拒，重新授予额度也不重放旧任务。再次核对原键、时间、行数和状态。
3. 待审核场景独立核对两份已交付任务及失效提醒。返回 AWO 后检查回执记录不变、旧控制方失效。

边界：首次中断是测试夹具向宿主进程交接账本，第二次为真实进程终止。恢复的 Codex 使用本地服务，并非原在线 draw。未运行在线 AGY 与 AWO 长时调度，未派发生产任务。生产诊断 rc.36、12 live。
