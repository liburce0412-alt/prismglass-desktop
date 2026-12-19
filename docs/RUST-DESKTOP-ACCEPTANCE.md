# Windows Rust 候选：差异及逐项验收表（Issue #1）

正式版参照：`a299711`（2.0.1），另核对 `83d308a` 修复。起点 `49b7159`。须在不同目录通过正常启动器运行；不得将正式安装或真实配置作为测试沙箱。每轮在草稿 PR 明确记录已测候选 SHA 和每行证据。未注明候选 SHA 的行 **没有** 候选功能通过记录。上轮 Windows build 是 C# 工作流，不是本次 Rust 验收。

同条件基线：内屏 150%、本文规定主题和壁纸（使用测试桌面）；外屏 100% 仅在双屏检查时使用。记录显示器方向、DPI、主题、文字缩放、窗口 DIP、渲染路径，以及先后顺序。在相同条件分别记录正式版和候选功能的实际结果；每次只用合成文件和隔离数据。不得开启未获授权的屏幕捕获；不可上传个人桌面、配置、路径或标识。手工截图不是必选，脱敏操作日志也可作为证据。

16 页通用步骤：从真实入口打开 → 上下滚动到底 → 操作每个子页、弹窗、展开区和取消按钮 → 保存并重开 → 模拟失败 → 检查恢复、返回焦点及是否影响相邻页面。**控件存在、DOM 测试或编译通过，都不能升级为整页通过。**

| ID | 页面／窗口 | 正式版依据（默认 `src/LiquidDesktop/`） | 输入／同条件操作 | 状态 | 实测证据／未解决差异 |
|---|---|---|---|---|---|
| P01 | 开始使用 | workspace.js / WorkspaceWindow.cs | 设置搜索、介绍、入口跳转、返回位置和键盘焦点 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。 |
| P02 | 启动与退出 | workspace.js / WorkspaceWindow.cs | 自启、托盘、快速进入、失败恢复及退出后系统状态 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。 |
| P03 | 外观 | workspace.js / WorkspaceWindow.cs | 主题、文字缩放、红绿灯位置、指针和减少动效 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。8602cf8/447ac77：外观文件恰好 1 MiB 可重开、实写失败保留原文件。 |
| P04 | 玻璃 | workspace.js / WorkspaceWindow.cs | 预设、保存自定义、恢复默认、透明度、实时背景和编辑器预览 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。b851ad3：编辑器合成 WebGL 回归验证预设切换和暂停。 |
| P05 | 天气城市 | workspace.js / WorkspaceWindow.cs | 目录、同名选择、取消、断网和过期。国内城市优先微软 MSN，保留代理，桌面与卡片显示相同来源及时间 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。5f2840e：MSN 本地样本时间与来源跨缓存不变，真实联网、原生卡片显示待测。 |
| P06 | 桌面组件 | workspace.js / WorkspaceWindow.cs | 启用、移动、锁定、每屏状态、照片选择和重启恢复 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。 |
| P07 | 应用中心设置 | workspace.js / WorkspaceWindow.cs | 应用来源、索引刷新、显示规则和管理入口 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。 |
| P08 | Dock | workspace.js / WorkspaceWindow.cs | 每屏底部、左侧、右侧，边距、放大、预览、固定顺序和唤起 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。be04af1：实际 2.0.1 Dock.lua 的 53 组底部图标与 Rust 匹配；尚未验证原版 Rainmeter 面板。 |
| P09 | 歌词 | workspace.js / WorkspaceWindow.cs | 播放、暂停、换歌、预览、样式保存和关闭后的资源释放 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。 |
| P10 | 快捷键 | workspace.js / WorkspaceWindow.cs | 注册、重复与冲突、撤销和关闭后的释放 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。 |
| P11 | 显示器 | workspace.js / DesktopPreferences.cs / WorkspaceWindow.cs | 负坐标、混合 DPI、热插拔、亮度、单屏开关和布局恢复 | 部分验证 | 2.0.1 会保留已断开的配置；修复后 Rust 也显示已保存且断开的条目，可修改离线设置，保持其边距/位置并在重新连接时读取，未对离线设备发硬件调用。可移植文件位址/字段冲突测试及实际工作台 DOM 合成断开/重连通过；物理热插拔、两屏和亮度仍待实测。 |
| P12 | 动效与省电 | workspace.js / WorkspaceWindow.cs | 暂停、恢复、减少动态效果、后台及静止状态资源消耗 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。b851ad3：四种暂停来源下，合成编辑器 500ms 内提交 0 帧、上传 0 次。不能据此推断整机功耗。 |
| P13 | 文字提取 | workspace.js / WorkspaceWindow.cs / NpuText.cs | 框选、取消、非方形图片文字位置、设备不可用及回退 | 部分验证 | 工作台取消现在终止自己的识别任务、丢弃迟到结果，结束后才可重试；合成浏览器和 2 项可移植等待/结果测试通过。当前屏提取与晾绳框选是两条入口。已运行固定真实模型；本机无 NPU 时明确返回错误，没有静默改用 CPU；实屏路径和 NPU 仍待测。 |
| P14 | iPad 伴随屏 | workspace.js / WorkspaceWindow.cs | 仅核对桌面端已有入口、缺失提示和返回 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。 |
| P15 | 检查更新 | workspace.js / WorkspaceWindow.cs | 当前版本、失败重试、完整性验证、旧包回退与配置保留 | 部分验证 | 3543939：真实页面在 6 组视口/文字组合可进入和滚动；未验证原生保存或整页功能。447ac77 的启动器模型：失败保留上一次就绪版本。按 2.0.1 改回桌面自动更新明确选择后才启用；本地持久化模型验证关闭时手查只读取渠道清单、无载荷、已暂存的网络版本不再试用，手动安装的版本独立识别。真实 Chromium 两档各 7 项覆盖查询、启用和检查期间撤销。真实相邻版本升级仍待测。 |
| P16 | 应用中心主视图 | workspace.js / app-center.js | 图标加载稳定后检查搜索、拼音、中文输入法、分页、分类、文件夹、右键、拖放和真实启动。检查 560×420、667×480、1000×720 DIP 以及文字 100% 和 130% | 部分验证 | 3543939：6 组视口各 21 项 DOM 操作通过（含拼音、合成中文输入、应用 ID 和请求版本）；未执行系统 IME 或启动应用。4d99ecc：同条件另外运行了 2.0.1 的实际页面资源，全部 6 组结果与候选一致。 |
| S01 | 首帧和退场 | StartupArtwork.cs / StartupTransition.cs | 冷/热启动及减少动效；弯曲玻璃、连笔 welcome、中文文案；实际桌面就绪才退场；记录帧时间和输入响应。 | 部分验证 | 447ac77：4 项就绪阶段/减少动效/笔迹模型回归通过，未量物理冷启动。 |
| S02 | 背景源与回退 | GlassWindow.cs / SideDock.cs | 黑底绿色动态、强反差静态、切换、超时和权限受限；分别打开侧栏、常用位置、Dock 和应用中心。逐屏记录采样矩形和来源；正常入口无测试纹理、错屏色或白缝。 | 部分验证 | 447ac77：2 项采样权限、3 项超时/恢复/重试模型通过，未验证实际动态壁纸。 |
| S03 | 顶栏和灵动岛 | TopIsland.cs | 先开岛/先开晾绳分别试；从空闲到通知、媒体等活动，展开/收起/框选/取消切换。单份时钟可读；每个按钮可见、可点、命中正确。 | 部分验证 | b185660：宿主已接入顶栏标记及目标区域预约；447ac77：带负坐标的避让几何通过。真实窗口两种顺序未在本机运行。 |
| S04 | 双侧栏 | SideDock.cs / sidedock.js | 两侧每个展开页和弹出卡片；切屏、拖动和重开。比较背景透视、边缘白缝和悬停后隐藏。 | 待实机 | 无同条件实机证据 |
| S05 | Dock 三边 | MonitorDock.cs / DockBackend.cs | 两屏分别试底/左/右边并切自动隐藏，逐项核对固定顺序、预览、回收站、运行标记、按压缩放和歌词过渡。 | 部分验证 | 447ac77：方向、DPI、遮挡及悬停时序模型通过；原版 Rainmeter 对照用例保留未运行。be04af1：已用 2.0.1 的真实 Lua 源码核对 6 套输入、53 个图标的 530 个几何数值；不是原生 Rainmeter 运行。 |
| S06 | 台前调度 | StageManager.cs / StageStrip.cs | 在隔离桌面开启三个测试窗口，切组、还原、关闭再开；窗口/缩略图关系正确，释放监听。 | 部分验证 | 7f4abbb：修复隐藏侧条仍占据工作区；带负坐标、左右及另一屏的 2 项实际共享算法测试通过。增加非可最小化窗口资格过滤，关闭时停止新窗口登记、拆分为独立组并激活；Linux 的 2 项实际共享模式测试通过。三窗口实景及 DWM 预览仍待实测。 |
| S07 | 玻璃材质 | glass-renderer.js / glass-materials.js | D3D11、WebGL 同屏对照；同主题、Sky/Astro、预设 A–J 和自定义；扫亮暗交界、拖动方向、文字对比、模糊/折射/高光/接缝。 | 部分验证 | a3cbd60：43 组 JS/Rust 材质解析一致；不表示两条 GPU 管线像素相等。160b4cb/73c9262：实际合成 WebGL 像素证实 A–J 在两种主题均可区分。J 的 2× 对 1× 平均 RGB 误差从 15.598 降至 4.752；未对照 D3D11 实屏。 |
| S08 | 普通窗口边框与按钮 | WorkspaceWindow.cs；交接 v4 / Marvis 规范 | 左右布局、关闭键外侧；14 DIP/9 DIP、组悬停、单键按压 +12%、135ms；拖出再回、失焦、捕获丢失取消。逐角核对约 20 DIP 连续圆角、八方向调整/拖动/贴靠/还原和阴影。 | 部分验证 | 3543939：Chromium 在 DPR 1/1.5 的 7 项灯按钮交互通过；连续圆角 4 条边/多 DPI 的模型通过。未实测 Win32 贴靠或窗口阴影。 |
| S09 | 歌词 | DockLyrics.cs / lyrics-settings.js | 逐项操作上一首/下一首、播放/暂停、无曲目、文字超长、样式保存、关闭；检查资源释放。 | 部分验证 | Windows CI 50515927533：8 套样式偏好持久化，使用合成曲目信息的匹配、取消与 LRC 时间模型实测通过。实际播放器和资源释放待测。 |
| S10 | 天气/背光 | WeatherData.cs / DisplayBrightness.cs | 选国内同名测试城市，核对 MSN、桌面及卡片来源/时间；断网/恢复，保留代理。内外屏分别调亮度并还原测试值。 | 部分验证 | 5f2840e：12 项天气模型及缓存用例通过；未验证真实联网、代理或显示器控制。 |
| S11 | 截图标注和晾绳 | FileShelf.cs / integrations/Pegline | 隔离测试图：系统框选、取消、标注、保存/上绳/回摆、跨应用拖放、重复图、仅取下/删除；只回收临时图。验证退出注销热键/监听，无外置 Pegline 或 Rainmeter。 | 部分验证 | 447ac77：合成 PNG 标注/裁剪、去重、重启取下、删除失败保留及晃动模型通过。未执行真实截图、注册热键或跨应用拖放。 |
| S12 | 本地识别工具和附属窗 | NpuText.cs / WorkspaceWindow.cs | 已知非方形测试文字图，选择、取消、设备不可用与回退；核对框坐标及窗口重开、关闭后的资源释放。 | 部分验证 | 真实 OpenVINO CPU：宽图/高图识别框与实际墨迹 IoU 为 0.561/0.613，三种纯色均无文字。未验证 Windows 框选、关闭恢复或 Intel NPU。 |
| S13 | 显示设备与性能 | MonitorDock.cs / DisplayBrightness.cs | 负坐标、150%/100% 混合 DPI 和插拔；记录冷启动首帧、帧间隔、输入延迟、停稳资源、跨屏移动，勿将截图数当性能数据。 | 待实机 | 无同条件实机证据 |
| S14 | 独立启动器、升级和回退 | AutoUpdateRuntime.cs / AutoUpdates.cs；Rust 专项 rust/validation/Test-ProductUpdate.ps1 | 独立临时安装目录使用真实相邻 N/N+1，验证完整性、下载中断/重试、就绪后提升、回退、保留配置与正式安装不变。不得用正式版 2.0.1 冒充 Rust N；仓库当前无已证实的较早 Rust 包。 | 部分验证 | b185660：Windows x64 交叉构建真实 ZIP、应用和启动器。447ac77：2 项更新模型通过。未验证真实版本升级和安装。3d99e86：独占干净目标生成可搬动 x64 ZIP，再读 7 项核对全部哈希。新增的 Windows 安装、卸载与测试结果只以对应 Actions 运行判定。 |
| S15 | 参照实现和许可 | 交接固定 WacOS 与 Serpantinum | 列固定版本与后续相关提交、对照文件、独立实现/未采用差异及许可归属；不得将参考图片当执行验收。 | 部分验证 | a3cbd60：[材质参照/许可决策](RUST-MATERIAL-REFERENCE.md) 记录固定来源、增量检查和不采用的实现；暂无视觉等价结论。 |
| W01 | 时钟 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W02 | 数码钟 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W03 | 日历 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W04 | 专注时刻 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W05 | 电池 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W06 | 系统性能 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W07 | 常用位置 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W08 | 随手工具 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W09 | 当前曲目 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W10 | 照片 1 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W11 | 照片 2 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W12 | 照片 3 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W13 | 照片 4 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W14 | 照片 5 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W15 | 照片 6 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W16 | 月相 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W17 | 呼吸光球 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W18 | 待办盆景 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W19 | 潮汐休息 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W20 | 日光窗 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W21 | 专注星仪 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W22 | 专注沙漏 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | Windows CI 50515927533：自有 HWND 的显示→隐藏→再显示、临时配置恢复通过；实际交互、内容和跨屏仍待同条件实测。 |
| W23 | 期待日历 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | 通过组件所在窗口物理中心选择显示器并请求原版左侧日历页，功能不可用时显示原生日历卡。两种 DPR 下共 10 项真实 Chromium 交互通过；混合物理屏与 HWND 回退仍按对应 Windows 证据核对。  Windows CI 50515927533 组件显隐及临时配置恢复通过。 |
| W24 | 天气 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 部分验证 | 5f2840e：卡片来源/时间表达式和天气缓存模型已验证；原生卡片、真实网络和相邻卡片组合仍待测。  Windows CI 50515927533 组件显隐及临时配置恢复通过。 |
| T01 | 随手记 | DesktopWidgets.cs / sidedock.js | 新建、改写、重开；取消输入不覆盖；两侧入口及重开保存状态一致。 | 部分验证 | 447ac77：临时文件验证笔记外部修改不被覆盖，冲突草稿可重试。73c9262 加入无屏幕读取的原生双入口冲突测试，结果以对应 Windows CI 为准。 |
| T02 | 待办 | DesktopWidgets.cs / shelf.js / FileShelf.cs | 添加、勾选、重开再删除测试项；两侧入口及重开保存状态一致。 | 部分验证 | `test_sidebar_tasks.py` 对实际右栏资源在 DPR 1/1.5 各验证 9 项；共享 Rust 模型实写临时数据，验证同名条目、陈旧请求、失败回滚及重开。原生窗口双入口实操以对应 Windows 运行结果复验。 |
| T03 | 倒计时 | DesktopWidgets.cs / sidedock.js | 启动、暂停/恢复和到期提示；两侧入口及重开保存状态一致。 | 部分验证 | 447ac77：暂停、重启和隐藏到期一次性触发的模型通过。 |
| T04 | 收藏链接 | DesktopWidgets.cs / sidedock.js | 添加、打开本地测试链接、编辑后移除；两侧入口及重开保存状态一致。 | 部分验证 | 3d99e86：同步添加、编辑、取消；2 项持久化/旧编辑冲突测试，73c9262 在 Chromium DPR 1/1.5 各 7 项通过。原生双窗口与系统启动待测。 |
| T05 | 计算器 | DesktopWidgets.cs / sidedock.js | 小数、负数与异常输入，清空后继续；两侧入口及重开保存状态一致。 | 部分验证 | 447ac77：2 项真实计算器引擎/文件回归通过（含优先级、小数、负数、除零、光标、保存与重开）；窗口仍待测。 |

## 当前可重复的自动化证据（不替代上表）

- `b6db279`：合成便携包导出回归 5/5，覆盖新文件名独占、允许文件清单、更改/不一致的清单与归档中内容变动，不包含真实用户文件。
- `2b429b1`：实际 Chromium DOM/鼠标/键盘，在 DPR 1 与 1.5 均通过拖出再回、失焦/丢失捕获和 Enter/Space；未测试 Windows WebView2 或物理屏。
- `8133664`：Linux→Windows x64 GNU 的锁定工作区全目标类型检查通过；不等于 Windows 运行。
- 每次恢复先核对同一 PR 的 base、最新代码、CI 和已记录失败。更新各行时附上传日志或日志节选、候选 SHA、环境、具体动作和结果。

## 可重复的候选证据

- [真实前端六种组合的结果](evidence/issue-1/workbench-dom.json)：安装 Playwright 和 Chromium 后，运行 `python -B rust/desktop/tests/test_workspace_matrix.py <chromium>`。DPR 1.5；每组 15 个设置页、21 项应用中心输入。应用采用合成元数据，只核对“打开”消息，不启动程序；原生文件保存、物理屏和 WebView2 仍需实测。
- [52 项实际执行的 Rust 用例](evidence/issue-1/portable-checks.txt)：仅含已执行的可移植层；原版 Rainmeter 真实对照单独列为未执行。Windows 专用显示后端不能在 Linux 主机原生运行。
- 从干净 Linux 源码树，备妥锁定依赖、Rust `x86_64-pc-windows-gnu`、MinGW GCC/objdump/windres 后执行 `python3 -B rust/packaging/cross_portable.py /绝对路径/输出`。生成无签名 ZIP 和独立 JSON 构建凭据；核对 SHA-256，解压到新目录，从 `prismglass-desktop-launcher.exe` 启动；不要覆盖正式安装。Windows 的正式打包和原生复验仍按交接脚本执行。

- [真实 2.0.1 资源、候选、单项原始数值与适用范围](evidence/issue-1/release-reference-and-fixtures.json)：设置页、应用中心、Dock 几何、编辑器、材质及收藏。原生 Windows 有自己的独立结果；请核对 Actions 对应 PR 头部版本，不能将本地类型检查算作运行。
- [24 个组件及 5 个工具的入口与现存差异](../rust/desktop/tests/PersonalToolsParity.md)。例：期待日历优先打开调用屏幕的原版侧栏日历页；左栏关闭或浏览器初始化失败时回退到独立原生卡片，仍需物理屏对照。逐项未通过或未验证仍然保留。
- Windows runner 执行完整目标类型检查、测试二进制链接、筛选的实际原生回归、便携包异地启动标识，以及真实独立 Inno 安装/快捷方式/卸载；结果以 [此 PR 的检查](https://github.com/liburce0412-alt/prismglass-desktop/pull/2/checks) 各步骤和构建凭据为准。CI 不发布、不合并，不以一次安装代替相邻旧包更新。
- 启动器另有 Windows 进程级自动用例 `windows::fixture_lifecycle::synthetic_candidate_requires_readiness_and_valid_assets`。只使用测试程序、临时配置和本地版本 0.0.7/0.0.8，不使用也不创建正式版本。覆盖子进程就绪才提升、退出未就绪时保留旧版、损坏文件不启动、就绪后回退和哨兵文件保留。Windows 交叉类型检查已通过；运行结果查本条 PR 对应检查。此用例不验证真实产品的 N/N+1 安装、网络下载或用户桌面。

- [CPU OCR 合成文字与空图证据](evidence/issue-1/ocr-generated-cpu.json)：原先纯白 680×190 图误报 “[”（置信度 0.5724）。只排除逐像素完全一致的识别区域，不设低对比阈值。修复后横、竖图正确输出 PRISMGLASS，白、黑、彩色空图无文字；这不是 NPU 实测。备妥 `scripts/SetupNpuTools.ps1` 固定的两个模型和依赖后，用 `python -B rust/desktop/tests/test_ocr_aspect.py --root <model-root> --device CPU --font <font>` 可重跑。

- 歌词 Windows CI 精确选择 7 个离线用例：8 个样式保存/重开、三种合成服务答复、取消过期结果、LRC 元数据/时间戳和空白行。不会访问在线音乐服务或个人曲库。只依据对应工作流的运行结果判断这些用例，不代替播放器/实际媒体会话验收。

**W01–W24 隔离交互范围：** 本次 PR 的 Windows 回归用例 `all_24_widget_lifecycles_show_hide_show_and_restore_without_screen_reads` 在非输入桌面逐个打开、隐藏、重新显示，核对实际窗口、位置、持久化开关，并用两次相反配置重启。工作流输出逐项 `WIDGET_LIFECYCLE`；只有完整用例通过并出现 `restored_all_24_across_two_starts=true` 才算这层全通过。关闭了设备数据、系统媒体、音量查询；不抓屏、不读取私人照片、不启动第三方程序。视觉、真实内容、跨屏拖动及传感器仍须另验。

- [Windows 运行 50515076574](https://github.com/liburce0412-alt/prismglass-desktop/actions/runs/50515076574/job/155867642690)：Windows 原生目标、所选回归和异地启动器已通过；单版本安装在开始菜单 .lnk 的旧字符串目标比较失败，原日志未报告实际路径，不据此认定安装验收通过。改为只读加载现有 Unicode 快捷方式，拒绝额外参数和不同/不存在目标，核对打开文件句柄的最终路径，再从已核验的目标读取实际构建号。Windows 专用五项正反夹具及真实安装复验必须以修正版 Actions 结果为准。
**P11 离线显示器复验：** `cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- monitor_preferences::` 使用临时设置文件，不枚举硬件。 `python -B rust/desktop/tests/test_offline_monitors.py <chromium>` 分别加载固定 2.0.1 和 Rust 页面资源，验证已断开的配置可修改、Rust 请求只授权指定字段、模拟重连保持值；明确不是显示器热插拔。Windows 的 `host::workspace::settings::monitor_tests::offline_dock_roundtrip_only_touches_the_target_and_preserves_prior_bytes` 另外使用两个临时显示器配置，检查真实 Dock 文件保存、重开以及错误回退时不改其他显示器；结果看对应 Windows CI 运行。

- [Windows CI 50515927533](https://github.com/liburce0412-alt/prismglass-desktop/actions/runs/50515927533)：候选树对应本地 ce3b33c。Windows 所选原生测试及异地打包启动身份均通过，安装快捷方式步骤旧比较失败。在私有非输入测试桌面对 24 款组件逐项真实 Show→Hide→Show 并重开配置；使用合成数据，未读取真实屏幕或硬件，不能代表 24 项实机全通过。
**P13 取消复验：** 固定 2.0.1 在取消时终止自己的识别子进程。旧 Rust 只丢弃结果接收器，识别子进程仍会运行，浏览器立即允许重试。运行 `python -B rust/desktop/tests/test_ocr_cancel.py <chromium>` 可在合成 WebView 主机下核验按钮与重试，运行 `cargo test --locked -p prismglass-desktop --bin prismglass-desktop -- recognition_job::` 可检查取消唤醒、拒绝同代迟到结果和新请求恢复。Windows 的 `local_tools::tests::cancel_owned_ocr_child_and_retry_with_a_new_job` 只启动本测试二进制作为可控子进程，不获取屏幕或调用 NPU。进程级结果以相应 Windows 运行检查为准。

### 实际 CI 证据：不要跨源码沿用绿灯

- [旧候选 fffceb7 的 Windows job](https://github.com/liburce0412-alt/prismglass-desktop/actions/runs/50518418173/job/155878070929) 已真实通过所选 Windows 原生测试、异地解包的构建身份与默认关闭更新、Inno 的隔离全新安装／读回 Start 菜单快捷方式／文件校验／卸载，以及独立 Unicode 快捷方式正反夹具。该轮 Linux 模型通过但浏览器编辑器步骤失败，不能称整轮通过。[旧候选的 Windows CI ZIP](https://github.com/liburce0412-alt/prismglass-desktop/actions/runs/50518418173/artifacts/17322047845) 不是新的修复版，不是正式发布，也未证明真实显示器条件。
- 已重建的候选修正了编辑器自身系统减弱动效的延迟判定。真实 Chromium 的子页可在父页 RAF 暂停时响应 OS；测试观察器使用独立时钟，仍要求每个 500ms 静止区间没有任何额外帧或纹理上传。24 小组件用例在确切原生命令收据后分别读窗口与磁盘状态，另有真实 Windows 文件占用夹具检查失败保留、释锁后成功。复验须看新候选同一运行，不用上轮绿灯填当前空白。
- 新 [合成便携程序预览](../rust/desktop/tests/PackagedPreview.md) 会实际启动稳定启动器、确认两次图形提交和自己的 HWND 重播。成功仅说明隔离的预览可见模式，不能替换完整 Windows 宿主、多显示器、功耗或 NPU 的设备证据。
