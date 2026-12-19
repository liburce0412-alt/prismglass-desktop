# 台前调度：窗口资格与验证边界

原版 `a299711:src/LiquidDesktop/StageManager.cs` 的枚举绕过无 `WS_MINIMIZEBOX` 的窗口，例如录屏工具控制窗；否则切组时后台窗口可能阻塞或被错误隐藏。本轮 Rust 候选在列出、注册、切组前以及运行中的移动/最小化提交前重新检查实际窗口样式。若应用在过渡期间撤销最小化能力，只恢复仍由台前调度拥有的旧位置，不强制再次移动。不会为了接管任意窗口启用该样式。

- `cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- stage_policy::tests`：原生 Linux 或 Windows 运行共享资格模型；无窗口或读取桌面。最大化按钮不能替代最小化按钮。
- Windows：`cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- stage::eligibility_tests::non_minimizable_window_is_rejected_before_grouping_or_applying_a_transition --exact`。只在隔离的非输入桌面构造自有窗口，核对拒绝入组、样式变化后的拒绝激活、未开始的过渡不移动/最小化，不启动恢复进程、不取缩略图或读取屏幕。
- 设置启用的浮动调度条扫描本屏可管理窗口并各自登记为单窗组。新发现只记录，不直接移动或最小化；只在已入组的前台应用发生切换或明确操作时安排窗口。关闭或退出后停止扫描、释放缩略图并恢复仍受台前调度管理的窗口。手动打开的管理面板仍支持明确选择窗口建组。
- 拆出后建立独立组并选中切换；使用保留的独立窗口尺寸/位置、同屏工作区边界和应用尺寸限制，不把上一个组的平铺尺寸当成独立尺寸。编组本身不改变任何窗口。
- `stage::singleton_tests::stage_enrollment_and_split_preserve_windows_until_activation`：同一隔离测试桌面用三个自有 HWND 验证重复扫描不重复入组、拆组选择、另一组不受影响、不在编组时改变位置或最小化。没有运行恢复进程、激活实际窗口、读取像素或注册缩略图。实际动画切换仍须 Windows 复验。
- S06 仍需 Windows 实际窗口和隔离测试数据：同屏组间切换、DWM 实时缩略图以及受保护内容的占位、动画逆转和恢复、退出后的 HWND 和监听清理、窗口关闭或重开。双屏、混合 DPI、全屏遮挡和跨屏组移动需要相应设备布局。不要捕获用户实际窗口。
