# 壁纸切换证据（不采集图片）

`PRISMGLASS_TRACE_BACKDROP=1` 仅开启宿主的壁纸状态日志。它**不会**打开实时背景、抓图、修改配置或记录壁纸文件名、窗口标题。只有状态变化才输出，前缀为 `PRISMGLASS_BACKDROP`。字段为进程内相对毫秒数、阶段、固定来源标签、显示器物理像素矩形（左、上、右、下，允许负数）、有效 DPI 和上传纹理尺寸；`texture_px=[0,0]` 表示该转换没有报告尺寸，不表示存在零像素纹理。对比多轮时另记候选提交与主题，不能跨进程直接比较相对毫秒数。

## 隔离验证

以下 PowerShell 7 命令使用已有的私有桌面测试脚本、临时配置及显式测试壁纸。使用从待测提交构建的二进制；不要运行正式安装中的程序。默认脚本用合成场景，不等于物理显示器、动态壁纸、真实交互或视觉效果通过验收。

```powershell
$exe = (Resolve-Path -LiteralPath '.\target\x86_64-pc-windows-gnu\release\prismglass-desktop.exe').Path
$out = Join-Path ([IO.Path]::GetTempPath()) ('prismglass-backdrop-' + [guid]::NewGuid())
$previous = $env:PRISMGLASS_TRACE_BACKDROP
try {
    $env:PRISMGLASS_TRACE_BACKDROP = '1'
    & .\rust\desktop\tests\TestIsolatedHost.ps1 -Executable $exe -OutputDirectory $out
    Get-ChildItem $out -Recurse -File -Filter '*.txt' |
        Select-String -Pattern '^PRISMGLASS_BACKDROP ' | ForEach-Object { $_.Line }
} finally {
    if ($null -eq $previous) { Remove-Item Env:PRISMGLASS_TRACE_BACKDROP -ErrorAction SilentlyContinue }
    else { $env:PRISMGLASS_TRACE_BACKDROP = $previous }
}
```

预期：显式夹具与实际 Windows 壁纸使用不同标签。正常启动首先使用配置的桌面底色，随后由每屏 WIC 解码器或已核验的动态壁纸播放器提供图像。日志中的 `static-ready` 是可用静态底层，若另有快照覆盖，不能凭这一行推断屏幕最终显示的像素。动态来源仅在实际读到并复核后记录 `snapshot-ready`，关闭实时背景不能新建 WGC 会话。读取/上传失败或挂起时，可回退到底色；快照释放和底层载入是分开的事件。

需在专用 Windows 测试账户另行复验静态/深色动态、跨屏热切换、权限拒绝、内屏 150% / 外屏 100% 等场景。使用测试壁纸、独立配置；不要向 PR 提交私有桌面截图、完整个人日志或真实壁纸路径。没有实际运行的组合标为待测，不要把夹具反推为实机结果。
