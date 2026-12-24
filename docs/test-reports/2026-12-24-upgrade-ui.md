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
