# 台前调度：窗口资格与验证边界

原版 `a299711:src/LiquidDesktop/StageManager.cs` 的枚举绕过无 `WS_MINIMIZEBOX` 的窗口，例如录屏工具控制窗；否则切组时后台窗口可能阻塞或被错误隐藏。本轮 Rust 候选在列出、注册、切组前以及运行中的移动/最小化提交前重新检查实际窗口样式。若应用在过渡期间撤销最小化能力，只恢复仍由台前调度拥有的旧位置，不强制再次移动。不会为了接管任意窗口启用该样式。

- `cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- stage_policy::tests`：原生 Linux 或 Windows 运行共享资格模型；无窗口或读取桌面。最大化按钮不能替代最小化按钮。
- Windows：`cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- stage::eligibility_tests::non_minimizable_window_is_rejected_before_grouping_or_applying_a_transition --exact`。只在隔离的非输入桌面构造自有窗口，核对拒绝入组、样式变化后的拒绝激活、未开始的过渡不移动/最小化，不启动恢复进程、不取缩略图或读取屏幕。
- 设置启用的浮动调度条扫描本屏可管理窗口并各自登记为单窗组。新发现只记录，不直接移动或最小化；只在已入组的前台应用发生切换或明确操作时安排窗口。关闭或退出后停止扫描、释放缩略图并恢复仍受台前调度管理的窗口。手动打开的管理面板仍支持明确选择窗口建组。
- 拆出后建立独立组并选中切换；使用保留的独立窗口尺寸/位置、同屏工作区边界和应用尺寸限制，不把上一个组的平铺尺寸当成独立尺寸。编组本身不改变任何窗口。
- `stage::singleton_tests::stage_enrollment_and_split_preserve_windows_until_activation`：同一隔离测试桌面用三个自有 HWND 验证重复扫描不重复入组、拆组选择、另一组不受影响、不在编组时改变位置或最小化。没有运行恢复进程、激活实际窗口、读取像素或注册缩略图。实际动画切换仍须 Windows 复验。
- S06 仍需 Windows 实际窗口和隔离测试数据：同屏组间切换、DWM 实时缩略图以及受保护内容的占位、动画逆转和恢复、退出后的 HWND 和监听清理、窗口关闭或重开。双屏、混合 DPI、全屏遮挡和跨屏组移动需要相应设备布局。不要捕获用户实际窗口。

### 拆组后原来那一侧也应恢复独立尺寸

2.0.1 `StageManager.Split` 不仅给拆出的窗口设置独立布局；当原组只剩一个窗口时，也给这个留下的窗口设置独立布局。起点 `477050c` 只处理了拆出的一侧，剩余窗口下次被选中时可能沿用合并时的平铺尺寸。修复只影响此次拆到一员的原组，不改变无关单窗组或仍有多员的组。

- 原版：`pwsh -NoProfile -File rust/desktop/tests/TestStageSplitReference.ps1`。从固定提交 `a299711` 提取并执行真实 `Split` 方法，比较两窗组和三窗组；非活动组、不接入系统窗口。仅证明原版如何设置后续布局，不是原版窗口截图或物理操作。
- 候选共享逻辑：`cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- stage_policy::tests`。六组输入覆盖选中重复、留下一个、留下多个、全部拆出、无关单窗以及该单窗已要求使用独立布局；旧分支“仅删除成员”的对照在第一组就失败。
- 候选 Windows：`cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- stage::singleton_tests::split_plans_original_bounds_for_both_windows_and_prunes_closed_groups --exact`。在非输入桌面创建三个自有 HWND，记录独立几何，手工布置其中两个模拟既有平铺，验证真实拆组和切换所用布局函数为两边分别给出各自独立几何，不移动无关窗口。关闭两侧后刷新组、激活剩余单窗、关闭并重新登记。未启动恢复进程、抓屏、枚举应用、发送全局输入或注册 DWM 缩略图。原生运行结果以对应提交的 Windows 检查为准；动画、焦点、跨屏和真实窗口视觉仍待实机。

独立尺寸只用于拆组后的首次成功布置。原版在首次布局时清除恢复标志，切出时读取当前窗口位置；实测固定原版的 `PrepareLayout` 与切出读取片段，可在「记住尺寸」模式下复现先还原、手工移动/缩放后再选中时保留新位置。旧 Rust 的标志不会清除，反复重用拆组前的旧矩形。候选只在成功提交本组位置的切换结束后清除标志（不提前消费被中断或仅保留原状的布局）。共享状态负对照验证旧矩形与新矩形不相同；同一个 Windows 三窗口用例还检查实际自有 HWND 改变尺寸位置后的下一次布局计划。它不模拟系统输入，不验证退出时的跨进程恢复或实机拖动。
