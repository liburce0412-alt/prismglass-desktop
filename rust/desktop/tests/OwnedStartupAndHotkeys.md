# 启动项与快捷键的无副作用回归

- P02：Windows 精确测试 `host::workspace::system::tests::startup_preserves_unrelated_shortcuts` 通过真实 Unicode Shell Link 在临时目录创建、读取并移除自己的快捷方式。它还验证系统标为禁用时的显示状态，以及拒绝改动同名异目标或不可识别的文件。禁用状态使用注入的样本，测试不读取或写入真实 Startup 文件夹或注册表、不启动程序。
- P10：`launcher_hotkey::tests` 运行产品使用的同一注册事务，使用内存注册表和假 owner，而非真实键盘。验证同一组合重设不做多余系统调用、无效键拒绝、组合冲突保留旧键、旧键释放失败即撤销新键、清空和退出时正确释放自己的组合；不会获取其他程序的键、注册真实全局快捷键或往任何窗口发键。
- Windows 精确测试 `host::workspace::system::tests::keyboard_shortcut_contract` 调用实际键名解析，覆盖 Ctrl/Alt/Shift、重复修饰、数字、F12、Space 和不合法输入。仍需物理 Windows 会话验证任务栏、真实按键分派、外部程序占用冲突、系统托盘及账户登录后的启动，不能从这里推成整页通过。
