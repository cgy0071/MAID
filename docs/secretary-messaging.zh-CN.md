# QQ 与微信工作账号：秘书私聊离线演示

[English](secretary-messaging.md)

在源码根目录使用 Python 3.10+。演示创建临时项目和独立的模拟工作账号，不登录平台、不连接生产宿主，也不使用娱乐机器人。退出时临时数据清除。Windows 安装包不包含此工具。

```powershell
python -B tools/secretary_demo.py both
```

```text
qq projects
weixin files demo
qq tasks demo
weixin reviews demo
qq draft new.md Write report
weixin confirm
qq confirm
:pending qq
```

前四条分别返回已授权项目、已登记文件快照、最近任务计数和审核轮次。文件清单只含相对名称、字节数和 UTC 修改时间，不读取正文；登记不代表审核通过。任务回执与 AWO 验收分开统计。另可试用 `qq status demo` 和 `weixin alerts demo`。

微信不能确认 QQ 的草稿，应显示 No current draft。QQ 确认后仍显示 No task dispatched。本机执行 `:pending qq` 核对目标、输出和剩余时间，再复制其输出的 `:simulate qq …` 模拟一次投递及回执，或使用 `:reject qq … 原因` 退回。冒号命令仅供本地控制台使用。输入 `quit` 退出。

## 连接器约定

离线工作进程按原任务键查询，不重复派发。持续处于 queued 或 sent 时，轮询等待从 1 秒逐步增加至最多 5 秒；回执被平台接受后回到 1 秒。空闲或仅等待已完成任务补齐回执时最多等待 15 秒。等待间隔不包含查询本身的耗时。

- 本机绑定工作账号、平台、发送者与私聊，按项目授予查询权限。只接收绑定人的直接文本。连接来源不能由消息正文指定。
- 连接器提交 channel、bindingId、chatId、eventId、text 五个字符串。前四项构成去重键，同键异文拒绝。换绑使用新编号。回复按 requestId 关联原请求、replyId 领取，不能跨渠道转发。
- QQ 使用原事件编号。微信回复上下文仅由连接器保管，失效后等待同一绑定的新私聊。仅明确未提交的回复可以重试；提交结果不明时待核对，平台接受不代表已读。
- 重启后若丢失读取进度，已保存的草稿即使过期，原事件完全相同的重放仍返回原记录。连接器可推进读取进度，无需重新发送预览。重放不会刷新微信回复上下文，也不会延长十分钟确认期限。
- 撤销后停止外发。重启按原键核对任务，不重复派发。文件传输、主动推送与真实平台送达不在演示范围。
- 撤销绑定或目标后，只有宿主核实仍在排队的任务才可请求取消。已发送任务只查状态。取消未确认或已发送未结束时，查询间隔逐步增加至 5 秒；只有无法核验的记录时，最多等待 15 秒。

本地核对时，在原绑定的 WorkChat 实例上调用 `chat.unresolved_replies(db)`，每行仅包含请求 ID、类型（query 查询、draft 草稿、confirm 确认）、状态和尝试次数。任务回执另用 `chat.unresolved_receipts(db)` 查询。两者都能核对已撤销的原绑定。sending 可能仍在发送，unknown 表示无法确认送达，两种状态都不能据此重发。

[离线回归用例](../tools/test_secretary_channel.py) · [工作账号入口](../tools/secretary_worker.py)
