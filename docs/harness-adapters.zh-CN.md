# 内置客户端适配器

MAID 将适配器编译进程序，用户无需安装插件。用 `maid --clients` 查看安装版能力，用 `maid --diagnose` 查看运行中的宿主。能读取历史，不代表可以安全退出客户端。

## 新增客户端

1. 在 [adapters.rs](../workbench/src/adapters.rs) 注册程序名和可选包名。默认普通启动、单次接收，不开放历史恢复和升级交接。检测安装状态时不能启动客户端。
2. 在 [adapters](../workbench/src/adapters) 中添加只读识别模块。按显示顺序检查当前可见行，测试旧提示、折行、草稿和其他客户端的输出。未知状态不能当作空闲。Hold 暂停投递；Reset 还要求重新授权接收。
3. 如需历史恢复，在 [history.rs](../workbench/src/history.rs) 严格检查项目归属与占用。区分会话 ID 和核验后的文件路径，测试重复记录、文件移动及项目不匹配。
4. 在隔离测试中确认输入为空、正常退出、身份一致且仅恢复一个窗口后，才能启用自动交接。手动退出与手动恢复分别声明。

宿主管理权限、接收额度、凭据、进程和写入。识别结果不能直接授权输入。新增启动策略需检查 [session.rs](../workbench/src/session.rs)，嵌入的运行时资源需纳入 [build.rs](../workbench/build.rs) 的宿主指纹。适配器源码会自动计入。

在仓库根目录运行 `cargo test --locked --manifest-path workbench/Cargo.toml`。单独使用隔离配置运行默认跳过的客户端专项测试，禁止使用工作中的项目窗口作为测试环境。
