# Windows 升级与恢复界面验收 · 2026-12-24

源包 rc.36（1dc868e3112bcf212d6caa03f6cc3f26c74cbc15030d8f2cdb1fababa0ef1a79），目标为 63b5cc4 归档仅在 Cargo.toml、Cargo.lock 改为 rc.37 的隔离构建（1de9d5219177a60bae60ce083ea7101fa2316c9be72b7b82143e0790f61d7ab7）。没有发布或替换本机。

使用 D:/anaconda/python.exe 3.12.4，在目标源码树使用更新后的验证脚本：

~~~powershell
& D:/anaconda/python.exe -B -X utf8 tools/verify_clients_offline.py D:/MAID-tests --review-pane --upgrade $oldZip $newZip
~~~

- 默认升级与带界面的升级各 9/9。后者使用独立 Cargo 输出目录，60×30 ConPTY 下点击 Conversation、确认 Enter 不能绕过待核实状态，点击 Restart 后看到 Codex 输入框，再核对身份与角色。包括单色草稿阻塞、部分退出重试、部分崩溃与两种显示模式各十次崩溃恢复。未使用生产历史。
- ZIP 验证及 --reader-exit 通过，含中文草稿、输入接管和三轮分屏退出。稳定版 0.11.2 与候选包在模拟下载下切换、缺包及损坏包拒装、保留索引通过。
- 反向尝试最初共用了同版本不同源码的测试构建，未通过宿主差异断言。改用独立目标目录和原 rc.36 源码后，rc.36 在预检明确拒绝替换较新宿主；不是降级成功。升级脚本现按轮隔离编译目录，--review-pane 使用当前 Python（需 pywinpty、psutil）。
- 正向测试的源宿主是 rc.36，不能证明 rc.37 作为源宿主遇到字符重叠时的行为。该画面仅有解析重放测试。未验证在线 AGY、真机 UU、生产升级或 AWO 无人值守。

## 追加：AGY 与源宿主测试

重新按上述两份 ZIP 的 SHA256 及版本校验解包，在先前获准且仍为空的两个独立目录分别运行 packaged_mixed_upgrade_live 和 packaged_secretary_upgrade_live，各通过一次。每轮使用新账本、真实 AGY、两条合成历史的 Codex，核对混合窗口恢复；秘书轮另有输入阻塞及重新预检。未扩大目录信任。两项均为 MAID 迁移测试，不涉及 AWO 调度。

增强 staged_windows_reopen_after_unbound_client_is_resolved：由当前源码的测试宿主处理单色底栏重叠、正常窗口和未绑定窗口。Windows PTY 模拟客户端，断言收到重叠画面；预检受阻时三窗口仍存活，分阶段处理、重连并解除阻塞后，原绑定 2/2，额外窗口 0。默认 Rust 测试 346 通过、62 忽略。此项验证宿主流程，不代表发布包在真实 Codex 自然重绘中触发过该画面。

追加验证后生产诊断为 rc.36、12 live。未执行生产切换、真机 UU 或 AWO 在线联调。

## 追加：正式版 0.11.2 直接迁移

源 ZIP SHA256 51868f7026babf1e5353fed418c0555e4ef32c8cef06dcde415e8aa303bc754b，与 GitHub 正式版资产一致。目标为本页 rc.37 隔离包。目标源码树同步新版测试脚本和 workbench/tests/unit/host.rs 后执行：

~~~powershell
& D:/anaconda/python.exe -B -X utf8 tools/verify_clients_offline.py D:/MAID-tests --from-0112 --upgrade $stableZip $newZip
~~~

旧宿主不提供身份查询，直接跑新版套件在迁移前报 Missing identities。专项限定源版本，旧端核对独立历史标记、窗口和角色字段；要求升级程序确认两个交接绑定，目标端逐项核对原生 ID、历史、角色、任务、交接和输入状态。首次用管道收集输出时测试未返回，停止该隔离宿主后改为文件记录。专项及全新目录命令复测均通过，恢复 2、额外 0。rc.36 → 候选包带恢复界面套件复测 9/9。

范围：真实 Codex CLI、合成历史、隔离账本。未验证 0.11.2 的 AGY、未绑定历史或生产数据。文件记录解决了测试等待，未证实外部程序使用管道收集升级结果时的行为。

## 追加：双管道等待与稳定版混合迁移

0.11.2 → 隔离 rc.37 的普通 AGY 加两个 Codex 迁移通过。随后将文件捕获改为并行读取 stdout、stderr，在升级进程结束后分别限时三秒等 EOF。双 Codex 场景在修复前复现退出码 0、两条管道均未结束。测试超时仅清理本轮隔离窗口。

在创建后台宿主前取消 Windows 非终端标准输出及错误输出句柄的继承。隔离 rc.38 ZIP SHA256 dd19abbcda9e3f2f07981ecb1567428dc7e88a4a00614cee5f39c24fa5438cf7（未发布）。D:/anaconda/python.exe 3.12.4，沿用已批准的空混合测试目录，不扩大信任。

- 0.11.2 → 隔离 rc.38：packaged_stable_0112_upgrade 及 packaged_mixed_upgrade_live 通过。分别验证两个、三个绑定；在读取两条管道 EOF 后才连接新宿主核对窗口、历史和角色。AGY 使用真实客户端新历史，Codex 使用隔离合成历史。
- rc.36 → 隔离 rc.38：--review-pane --upgrade 9/9，Windows ZIP --reader-exit 通过。Rust 默认 346 通过、63 跳过。
- 未验证旧正式版未绑定秘书自动找回、真实 UU 设备或 AWO 在线无人值守。没有替换生产程序。

## 追加：0.11.2 仅留秘书配置

packaged_secretary_upgrade_live 使用上面的 0.11.2 与隔离 rc.38 ZIP，在已批准的空秘书目录内生成新的 AGY 历史。模拟旧秘书已退出，仅留下 client、cwd 的 secretary.json。两个 Codex 迁移后，秘书入口仅一个、停止且未绑定；批量恢复没有启动它。第一次直接指定核实的原生键通过，第二次从历史目录查询结果按已知 ID 选择，再调用 Relink 通过。核对同一入口、秘书标识、接收额度零、原生 ID、RESUMED_OK 历史标记与空输入框。未模拟用户鼠标点击，也未测试旧秘书仍在运行时的退出过程。此项不允许按时间或目录猜测绑定。
