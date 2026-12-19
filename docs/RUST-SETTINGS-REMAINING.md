# 工作台设置：仍需与 2.0.1 核对的冲突保护

固定正式版 `a299711` 的 `WorkspaceWindow.cs` 把工作台发送的 revision 交给 `DesktopPreferences.Apply`。后者在事务里重新读取设置，拒绝过期 revision，并在写入前再检查记录的源文件签名。这个保证包括来自其他入口的更新，而不只是坏文件保护。

Rust 工作台 `src/LiquidDesktop/workspace.js::sendPatch` 仍携带 revision；`rust/desktop/src/workspace/mod.rs::dispatch` 把 `changes` 交给 `Workspace::apply`，没有核对通用 revision。`workspace/settings.rs::apply` 从宿主当前值开始、只变更请求字段，因此不能据此说所有字段会被旧设置覆盖。但同字段的并发内容没有同等防护，整组发出的 `glassPresets`、`glassOverrides` 和卡片顺序尤其值得复验。原子文件写入、工作台单批等待回执，不能替代并发冲突校验。P11 的显示器字段前值保护、收藏及待办的快照保护是单项保护，不代表整个设置系统已达到正式版语义。

先做隔离测试：用两份合成编辑快照，令另一入口先更新同一自定义预设/顺序；随后送旧快照，核对磁盘和工作台是否同时保留最新内容与可重试草稿。再检查不同字段独立合并、嵌入材质编辑器编辑中收到主机更新、保存错误/重连，以及原始 2.0.1 路径。建议在所有相关写入入口采用同一可校验政策后才勾选通过。这里是源码差异，未在真实 Windows 双入口上执行该复现。
