# PrismGlass Windows 桌面重写交接

本分支提供 0.1.5 开发快照。以 [2.0.1 正式版提交](https://github.com/liburce0412-alt/prismglass-desktop/tree/a299711) 的页面和行为为起点，结合 [分支基点](https://github.com/liburce0412-alt/prismglass-desktop/tree/83d308a) 的后续修复。正式版在仓库根目录使用 C# 构建，Rust 版使用根目录的 Cargo 工作区。两者共享部分 WebView2 资源，对照时要在独立目录检出原版，避免拿修改过的脚本作对照。

范围限 Windows x64 桌面。保留必要的 WebView2、WebGL、DirectComposition 和 D3D11 渲染。工作区只收录 desktop、display、launch、shelf、weather、widgets 六个包。沿用伴随屏设置入口及已有状态，投屏、伴随宿主和独立远程桌面另行处理。不要在这条分支部署到正式安装或变更用户配置。

## 从代码开始

使用 Windows、PowerShell 7、Git、Node.js 和支持 Rust 2024 版的稳定工具链。以下命令按 x64 GNU 工具链编写，需要 MinGW-w64 的 gcc、dlltool 和 windres。运行工作台需要 WebView2 Runtime。首次取依赖需要联网，后续可加 `--offline`。

```powershell
$tc = '+stable-x86_64-pc-windows-gnu'
cargo $tc metadata --format-version 1 --locked --no-deps
cargo $tc check --locked --workspace --all-targets
cargo $tc test --locked --workspace --no-run
cargo $tc test --locked -p prismglass-desktop --bin prismglass-desktop -- status_bar::tests::idle_calendar_uses_an_icon_sized_hit_and_activity_restores_the_wide_clock --exact
cargo $tc test --locked -p prismglass-weather --lib -- msn_is_first_and_its_current_local_day_survives_a_cache_only_restart
node tests/TestWeatherPresentation.js
```

普通 Linux 构建会跳过许多 Windows 路径。已有的 [Windows build](../.github/workflows/build.yml) 检查原版。交接 PR 请单列 Rust 的 Windows 检查记录。先看 [桌面打包脚本](../rust/packaging/Build-Products.ps1)，显式指定 `-Product Desktop`、`-Toolchain stable-x86_64-pc-windows-gnu`、`-Iscc` 和独立输出目录，便携预览加 `-PortableDesktop`。用生成的桌面启动器走正常入口，保留旧包、正式安装、个人数据和代理设置。

## 最先复现的三组问题

| 现象 | 源码入口和当前状态 | 验收动作 |
| --- | --- | --- |
| 顶栏中间和右侧重复日期时间，截图晾绳被灵动岛压住 | [布局](../rust/desktop/src/status_bar.rs)、[绘制](../rust/desktop/src/island_ink.rs)、[宿主](../rust/desktop/src/host.rs)、[晾绳](../rust/shelf/src/win.rs)。交接分支将宿主命中和工作台自检接入 `Layout::for_panel`。检查 `PrismGlass.TopSurface` 的窗口标记和 `reserve_top_surface` 的调用时机，已有接口仍需接入宿主。 | 空闲时中央显示日期和时间，右侧保留日历入口。活动接管中央时仍可读到时间。分别先开晾绳和先开岛，再切换展开、收起、框选和取消。逐个点击工具，检查悬停、边缘唤起、实际命中和跨屏位置。 |
| 黑色动态壁纸下出现蓝白条纹或山形背景，几个表面像用了不同壁纸 | [壁纸](../rust/desktop/src/wallpaper.rs)、[实时背景](../rust/desktop/src/optical_live.rs)、[宿主](../rust/desktop/src/host.rs)、[工作台](../rust/desktop/src/workspace/mod.rs)。核对 `reference_wallpaper`、`wallpaper_ready`、`neutral`、`--fixture-wallpaper`。开发快照里中性回退尚未接入。 | 将正常启动和测试纹理分开复现。记录各屏实际背景源、采样矩形、DPI、加载失败及切换时序。验证不同静态壁纸、动态壁纸、超时、关闭实时采样、权限受限和热切换。测试夹具和实际壁纸要分开记录，不能只凭截图推断原因。 |
| 顶栏、侧栏、Dock、应用中心和设置透光程度不一致，“常用位置”边缘有白色接缝 | [原生着色器](../rust/desktop/src/optical.hlsl)、[共享材质](../src/LiquidDesktop/glass-materials.js)、[网页渲染](../src/LiquidDesktop/glass-renderer.js)、[侧栏容器](../rust/desktop/src/sidebar_web.rs)。检查透明网页、原生底层和悬浮卡片是否重复铺底、裁角或画边。 | 同一壁纸、主题、材质、透明度和缩放下并排检查各表面。亮暗边界要能透出并随拖动正确变化，文字清楚，卡片、选中态和弹窗不能漏白。覆盖 Sky、Astro、A–J 及自定义预设。 |

## 视觉与操作基准

- 统一玻璃的背景坐标、模糊、着色、折射、边缘反射、文字区域明暗和动画节奏。按各窗口用途调整层次。保留暗色和亮色主题、跟手高光、减少动态效果和原有材质设置。
- 对照 [WacOS 固定版本](https://github.com/renzyxreal/WacOS/tree/938a8dd050742915da6a25122fb63ea64e3ed103/rust-teste) 并检查该提交后的相关增量。逐项记录采用或未采用的做法。`comum/src/liquido_gpu.rs` 对照轮廓法线、RGB 色散、mip 模糊和边缘反射，`comum/src/liquido.rs` 对照染色与弹簧，`apps/ajustes/src/liq.rs` 对照滑杆、开关与按压反馈。此前只做了部分对应，距离场融合、半分辨率优化和逐控件镜片仍需评估。蛇形桌面参考 Serpantinum 玻璃预设。复用外部源码前核实许可和署名，记录来源提交与具体改动。
- [普通窗口](../rust/display/src/chrome.rs) 移除系统标题栏和重复外框。v4 红绿灯内嵌在首行，支持左右换位，关闭键靠外。直径 14 DIP、间隙 9 DIP。组内悬停一起显示符号，失焦呈灰色，按住仅当前按钮放大 12%，命中区不变，过渡 135 ms。拖出后再拖回、失焦或失去捕获均取消按压。检查关闭、最小化、最大化、还原、拖动、系统贴靠及八方向缩放。
- 普通窗口参考 Marvis 的连续大圆角，参考半径约 20 DIP，150% 下约 30 物理像素。逐角核对边缘、裁切、透明区、阴影和点击，最大化或贴靠按实际状态收边，恢复时重建轮廓。保留开场弯曲玻璃、连笔 welcome 和“我们的心愿是世界和平”。进度对应真实就绪阶段，桌面可交互时退场。

## 逐页验收表

对照 [工作台](../src/LiquidDesktop/workspace.js)、[应用中心](../src/LiquidDesktop/app-center.js)、[Rust 宿主](../rust/desktop/src/workspace/) 及 [交互用例](../rust/desktop/tests/WorkspaceCases.mjs)。每页包括滚动区、折叠区、弹窗和保存后的状态。历史检查中原版 48 个视口使用离屏 WebView，预览 75 个视口来自另一候选的桌面窗口，两侧条件不同。交接后请按新提交重取同条件证据。

| 页 | 应核对的结果 |
| --- | --- |
| 开始使用 | 设置搜索、介绍、入口跳转、返回位置和键盘焦点 |
| 启动与退出 | 自启、托盘、快速进入、失败恢复及退出后系统状态 |
| 外观 | 主题、文字缩放、红绿灯位置、指针和减少动效 |
| 玻璃 | 预设、保存自定义、恢复默认、透明度、实时背景和编辑器预览 |
| 天气城市 | 目录、同名选择、取消、断网和过期。国内城市优先微软 MSN，保留代理，桌面与卡片显示相同来源及时间 |
| 桌面组件 | 启用、移动、锁定、每屏状态、照片选择和重启恢复 |
| 应用中心设置 | 应用来源、索引刷新、显示规则和管理入口 |
| Dock | 每屏底部、左侧、右侧，边距、放大、预览、固定顺序和唤起 |
| 歌词 | 播放、暂停、换歌、预览、样式保存和关闭后的资源释放 |
| 快捷键 | 注册、重复与冲突、撤销和关闭后的释放 |
| 显示器 | 负坐标、混合 DPI、热插拔、亮度、单屏开关和布局恢复 |
| 动效与省电 | 暂停、恢复、减少动态效果、后台及静止状态资源消耗 |
| 文字提取 | 框选、取消、非方形图片文字位置、设备不可用及回退 |
| iPad 伴随屏 | 仅核对桌面端已有入口、缺失提示和返回 |
| 检查更新 | 当前版本、失败重试、完整性验证、旧包回退与配置保留 |
| 应用中心主视图 | 图标加载稳定后检查搜索、拼音、中文输入法、分页、分类、文件夹、右键、拖放和真实启动。检查 560×420、667×480、1000×720 DIP 以及文字 100% 和 130% |

## 整机与交付

1. 对照 [顶栏](../src/LiquidDesktop/TopIsland.cs)、[侧栏](../src/LiquidDesktop/SideDock.cs)、[文件架](../src/LiquidDesktop/FileShelf.cs)、[组件](../src/LiquidDesktop/DesktopWidgets.cs)、[Rainmeter 皮肤](../rainmeter/PrismGlass/) 和 [Pegline](../integrations/Pegline/)。遍历顶栏和岛各状态、双侧栏全部展开页、Dock、多窗口台前调度、天气、背光和所有附属窗口。核对 18 个组件和 6 个照片槽，以及随手记、待办、倒计时、收藏链接、计算器五个工具。
2. 不依赖外置 Rainmeter 或 Pegline，验证截图、系统框选、取消、标注、保存、上绳、回摆、跨应用拖放、重复图片处理、仅取下和删除。回收站测试只用临时图片。验证关闭后注销热键和监听。
3. [隔离测试](../rust/desktop/tests/TestDesktopSuite.ps1) 和 [工作台](../rust/desktop/tests/TestWorkspace.ps1)、[各表面](../rust/desktop/tests/TestRustSurfaces.ps1)、[侧栏](../rust/desktop/tests/TestComposedSidebars.ps1)、[物理屏](../rust/desktop/tests/TestPhysicalDesktopRound.ps1) 脚本用途不同。运行前核对参数和交互权限。物理复验以内屏 150% 为主，外屏 100% 仅作双屏检查。记录冷启动首帧、动画连续性、输入延迟、停稳后开销，以及跨屏移动和缩放。证据使用测试数据，避免个人桌面与配置入库。
4. [更新回退脚本](../rust/validation/Test-ProductUpdate.ps1) 对本轮已有包使用 `-Product Desktop`、`-DesktopBaseline`、`-DesktopCandidate` 和独立临时目录，按脚本参数指定工具链及其他输入。旧的自动模拟版本路径假定工作区含 companion 和 0.1.0，且缺少工作台网页输入。不要用该路径判断 0.1.5 已完成回归。
5. PR 对每行列出正式版依据、测试输入、实际结果、截图或日志、未验证项和可复现差异。实机证据要注明候选提交、DPI、主题、显示器和渲染路径。缺设备的项目标为待测。提供能独立打开的候选包和复现步骤，等待审阅，不自动合并或发布。
