# Windows Rust 候选：差异及逐项验收表（Issue #1）

正式版参照：`a299711`（2.0.1），另核对 `83d308a` 修复。起点 `49b7159`。须在不同目录通过正常启动器运行；不得将正式安装或真实配置作为测试沙箱。每轮在草稿 PR 明确记录已测候选 SHA 和每行证据。未注明候选 SHA 的行 **没有** 候选功能通过记录。上轮 Windows build 是 C# 工作流，不是本次 Rust 验收。

同条件基线：内屏 150%、本文规定主题和壁纸（使用测试桌面）；外屏 100% 仅在双屏检查时使用。记录显示器方向、DPI、主题、文字缩放、窗口 DIP、渲染路径，以及先后顺序。在相同条件分别记录正式版和候选功能的实际结果；每次只用合成文件和隔离数据。不得开启未获授权的屏幕捕获；不可上传个人桌面、配置、路径或标识。手工截图不是必选，脱敏操作日志也可作为证据。

16 页通用步骤：从真实入口打开 → 上下滚动到底 → 操作每个子页、弹窗、展开区和取消按钮 → 保存并重开 → 模拟失败 → 检查恢复、返回焦点及是否影响相邻页面。**控件存在、DOM 测试或编译通过，都不能升级为整页通过。**

| ID | 页面／窗口 | 正式版依据（默认 `src/LiquidDesktop/`） | 输入／同条件操作 | 状态 | 实测证据／未解决差异 |
|---|---|---|---|---|---|
| P01 | 开始使用 | workspace.js / WorkspaceWindow.cs | 设置搜索、介绍、入口跳转、返回位置和键盘焦点 | 待实机 | 无同条件实机证据 |
| P02 | 启动与退出 | workspace.js / WorkspaceWindow.cs | 自启、托盘、快速进入、失败恢复及退出后系统状态 | 待实机 | 无同条件实机证据 |
| P03 | 外观 | workspace.js / WorkspaceWindow.cs | 主题、文字缩放、红绿灯位置、指针和减少动效 | 待实机 | 无同条件实机证据 |
| P04 | 玻璃 | workspace.js / WorkspaceWindow.cs | 预设、保存自定义、恢复默认、透明度、实时背景和编辑器预览 | 待实机 | 无同条件实机证据 |
| P05 | 天气城市 | workspace.js / WorkspaceWindow.cs | 目录、同名选择、取消、断网和过期。国内城市优先微软 MSN，保留代理，桌面与卡片显示相同来源及时间 | 待实机 | 无同条件实机证据 |
| P06 | 桌面组件 | workspace.js / WorkspaceWindow.cs | 启用、移动、锁定、每屏状态、照片选择和重启恢复 | 待实机 | 无同条件实机证据 |
| P07 | 应用中心设置 | workspace.js / WorkspaceWindow.cs | 应用来源、索引刷新、显示规则和管理入口 | 待实机 | 无同条件实机证据 |
| P08 | Dock | workspace.js / WorkspaceWindow.cs | 每屏底部、左侧、右侧，边距、放大、预览、固定顺序和唤起 | 待实机 | 无同条件实机证据 |
| P09 | 歌词 | workspace.js / WorkspaceWindow.cs | 播放、暂停、换歌、预览、样式保存和关闭后的资源释放 | 待实机 | 无同条件实机证据 |
| P10 | 快捷键 | workspace.js / WorkspaceWindow.cs | 注册、重复与冲突、撤销和关闭后的释放 | 待实机 | 无同条件实机证据 |
| P11 | 显示器 | workspace.js / WorkspaceWindow.cs | 负坐标、混合 DPI、热插拔、亮度、单屏开关和布局恢复 | 待实机 | 无同条件实机证据 |
| P12 | 动效与省电 | workspace.js / WorkspaceWindow.cs | 暂停、恢复、减少动态效果、后台及静止状态资源消耗 | 待实机 | 无同条件实机证据 |
| P13 | 文字提取 | workspace.js / WorkspaceWindow.cs | 框选、取消、非方形图片文字位置、设备不可用及回退 | 待实机 | 无同条件实机证据 |
| P14 | iPad 伴随屏 | workspace.js / WorkspaceWindow.cs | 仅核对桌面端已有入口、缺失提示和返回 | 待实机 | 无同条件实机证据 |
| P15 | 检查更新 | workspace.js / WorkspaceWindow.cs | 当前版本、失败重试、完整性验证、旧包回退与配置保留 | 待实机 | 无同条件实机证据 |
| P16 | 应用中心主视图 | workspace.js / app-center.js | 图标加载稳定后检查搜索、拼音、中文输入法、分页、分类、文件夹、右键、拖放和真实启动。检查 560×420、667×480、1000×720 DIP 以及文字 100% 和 130% | 待实机 | 无同条件实机证据 |
| S01 | 首帧和退场 | StartupArtwork.cs / StartupTransition.cs | 冷/热启动及减少动效；弯曲玻璃、连笔 welcome、中文文案；实际桌面就绪才退场；记录帧时间和输入响应。 | 待实机 | 无同条件实机证据 |
| S02 | 背景源与回退 | GlassWindow.cs / SideDock.cs | 黑底绿色动态、强反差静态、切换、超时和权限受限；分别打开侧栏、常用位置、Dock 和应用中心。逐屏记录采样矩形和来源；正常入口无测试纹理、错屏色或白缝。 | 待实机 | 无同条件实机证据 |
| S03 | 顶栏和灵动岛 | TopIsland.cs | 先开岛/先开晾绳分别试；从空闲到通知、媒体等活动，展开/收起/框选/取消切换。单份时钟可读；每个按钮可见、可点、命中正确。 | 待实机 | 无同条件实机证据 |
| S04 | 双侧栏 | SideDock.cs / sidedock.js | 两侧每个展开页和弹出卡片；切屏、拖动和重开。比较背景透视、边缘白缝和悬停后隐藏。 | 待实机 | 无同条件实机证据 |
| S05 | Dock 三边 | MonitorDock.cs / DockBackend.cs | 两屏分别试底/左/右边并切自动隐藏，逐项核对固定顺序、预览、回收站、运行标记、按压缩放和歌词过渡。 | 待实机 | 无同条件实机证据 |
| S06 | 台前调度 | StageManager.cs / StageStrip.cs | 在隔离桌面开启三个测试窗口，切组、还原、关闭再开；窗口/缩略图关系正确，释放监听。 | 待实机 | 无同条件实机证据 |
| S07 | 玻璃材质 | glass-renderer.js / glass-materials.js | D3D11、WebGL 同屏对照；同主题、Sky/Astro、预设 A–J 和自定义；扫亮暗交界、拖动方向、文字对比、模糊/折射/高光/接缝。 | 待实机 | 无同条件实机证据 |
| S08 | 普通窗口边框与按钮 | WorkspaceWindow.cs；交接 v4 / Marvis 规范 | 左右布局、关闭键外侧；14 DIP/9 DIP、组悬停、单键按压 +12%、135ms；拖出再回、失焦、捕获丢失取消。逐角核对约 20 DIP 连续圆角、八方向调整/拖动/贴靠/还原和阴影。 | 待实机 | 无同条件实机证据 |
| S09 | 歌词 | DockLyrics.cs / lyrics-settings.js | 逐项操作上一首/下一首、播放/暂停、无曲目、文字超长、样式保存、关闭；检查资源释放。 | 待实机 | 无同条件实机证据 |
| S10 | 天气/背光 | WeatherData.cs / DisplayBrightness.cs | 选国内同名测试城市，核对 MSN、桌面及卡片来源/时间；断网/恢复，保留代理。内外屏分别调亮度并还原测试值。 | 待实机 | 无同条件实机证据 |
| S11 | 截图标注和晾绳 | FileShelf.cs / integrations/Pegline | 隔离测试图：系统框选、取消、标注、保存/上绳/回摆、跨应用拖放、重复图、仅取下/删除；只回收临时图。验证退出注销热键/监听，无外置 Pegline 或 Rainmeter。 | 待实机 | 无同条件实机证据 |
| S12 | 本地识别工具和附属窗 | NpuText.cs / WorkspaceWindow.cs | 已知非方形测试文字图，选择、取消、设备不可用与回退；核对框坐标及窗口重开、关闭后的资源释放。 | 待实机 | 无同条件实机证据 |
| S13 | 显示设备与性能 | MonitorDock.cs / DisplayBrightness.cs | 负坐标、150%/100% 混合 DPI 和插拔；记录冷启动首帧、帧间隔、输入延迟、停稳资源、跨屏移动，勿将截图数当性能数据。 | 待实机 | 无同条件实机证据 |
| S14 | 独立启动器、升级和回退 | rust/validation/Test-ProductUpdate.ps1 | 独立临时安装目录使用真实相邻 N/N+1，验证完整性、下载中断/重试、就绪后提升、回退、保留配置与正式安装不变。不得用正式版 2.0.1 冒充 Rust N；仓库当前无已证实的较早 Rust 包。 | 待实机 | 无同条件实机证据 |
| S15 | 参照实现和许可 | 交接固定 WacOS 与 Serpantinum | 列固定版本与后续相关提交、对照文件、独立实现/未采用差异及许可归属；不得将参考图片当执行验收。 | 待实机 | 无同条件实机证据 |
| W01 | 时钟 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W02 | 数码钟 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W03 | 日历 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W04 | 专注时刻 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W05 | 电池 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W06 | 系统性能 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W07 | 常用位置 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W08 | 随手工具 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W09 | 当前曲目 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W10 | 照片 1 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 待实机 | 无同条件实机证据 |
| W11 | 照片 2 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 待实机 | 无同条件实机证据 |
| W12 | 照片 3 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 待实机 | 无同条件实机证据 |
| W13 | 照片 4 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 待实机 | 无同条件实机证据 |
| W14 | 照片 5 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 待实机 | 无同条件实机证据 |
| W15 | 照片 6 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。选择不同的合成测试照片，分别重开检查不串槽。 | 待实机 | 无同条件实机证据 |
| W16 | 月相 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W17 | 呼吸光球 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W18 | 待办盆景 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W19 | 潮汐休息 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W20 | 日光窗 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W21 | 专注星仪 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W22 | 专注沙漏 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W23 | 期待日历 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| W24 | 天气 | DesktopWidgets.cs / rainmeter/PrismGlass | 启用、启停、移动、锁定；切屏并重启，对照位置、布局和交互。核对内容、空状态或数据源失败表现。 | 待实机 | 无同条件实机证据 |
| T01 | 随手记 | DesktopWidgets.cs / sidedock.js | 新建、改写、重开；取消输入不覆盖；两侧入口及重开保存状态一致。 | 待实机 | 无同条件实机证据 |
| T02 | 待办 | DesktopWidgets.cs / sidedock.js | 添加、勾选、重开再删除测试项；两侧入口及重开保存状态一致。 | 待实机 | 无同条件实机证据 |
| T03 | 倒计时 | DesktopWidgets.cs / sidedock.js | 启动、暂停/恢复和到期提示；两侧入口及重开保存状态一致。 | 待实机 | 无同条件实机证据 |
| T04 | 收藏链接 | DesktopWidgets.cs / sidedock.js | 添加、打开本地测试链接、编辑后移除；两侧入口及重开保存状态一致。 | 待实机 | 无同条件实机证据 |
| T05 | 计算器 | DesktopWidgets.cs / sidedock.js | 小数、负数与异常输入，清空后继续；两侧入口及重开保存状态一致。 | 待实机 | 无同条件实机证据 |

## 当前可重复的自动化证据（不替代上表）

- `b6db279`：合成便携包导出回归 5/5，覆盖新文件名独占、允许文件清单、更改/不一致的清单与归档中内容变动，不包含真实用户文件。
- `2b429b1`：实际 Chromium DOM/鼠标/键盘，在 DPR 1 与 1.5 均通过拖出再回、失焦/丢失捕获和 Enter/Space；未测试 Windows WebView2 或物理屏。
- `8133664`：Linux→Windows x64 GNU 的锁定工作区全目标类型检查通过；不等于 Windows 运行。
- 每次恢复先核对同一 PR 的 base、最新代码、CI 和已记录失败。更新各行时附上传日志或日志节选、候选 SHA、环境、具体动作和结果。
