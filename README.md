<p align="center">
  <img src="assets/rusth.svg" width="76" height="76" alt="Rusth">
</p>
<h1 align="center">Rusth</h1>
<p align="center">面向 Windows 的高性能 SSH 终端与 SFTP 文件管理器</p>
<p align="center"><strong>Windows x64</strong> · Rust + GPUI · <a href="LICENSE">MIT</a> · <a href="README.en.md">English</a></p>

Rusth 使用 GPUI 的 GPU 加速渲染。查看持续刷新的日志时，终端会把多条输出合并到一次重绘中。后台标签页也会继续接收输出，无需反复重绘当前窗口。

在终端里 `cd` 到项目目录，右侧文件列表可以跟着切换。选一个文件下载、编辑并回传，或切到命令页插入常用命令，终端始终留在同一个窗口。

![Rusth 连接 WSL Ubuntu，左侧为 Bash，右侧为当前目录的远程文件](docs/images/bash.png)

## 安装

在 [GitHub Releases](https://github.com/jyungit/Rusth/releases/latest) 的 **Assets** 中选择一个 Windows x64 包，也可以[从源码构建](#从源码构建)。

| 文件 | 使用方式 |
| --- | --- |
| `Rusth-<版本>-windows-x64-Setup.exe` | 安装到当前用户，从开始菜单启动 |
| `Rusth-<版本>-windows-x64.zip` | 解压后运行 `rusth.exe`，也会使用当前用户的配置目录 |
| `SHA256SUMS.txt` | 包含以上两个文件的 SHA-256 校验值 |

当前构建未做 Windows 代码签名。下载后可在 PowerShell 运行 `Get-FileHash .\Rusth-*.zip -Algorithm SHA256`，对照同一版的 `SHA256SUMS.txt` 核对完整性。安装版将通配符换为 `*Setup.exe`。运行客户端无需安装 Rust、Node.js 或 WebView2。

## 从一次连接开始

1. **连接服务器** · `Ctrl+N` 新建连接，支持密码与私钥。首次连接时，从可信渠道核对服务器主机指纹。
2. **处理文件** · 开启目录跟随后，文件页会跟随 Shell 的工作目录。拖入文件即可上传，右键可以下载、查看属性或在本地打开。删除操作可设置撤销倒计时。
3. **复用命令** · 单击历史命令将它插入终端，点击发送按钮才会立即执行。可以置顶常用命令，也可以从终端右侧的标记跳回命令输出。
4. **切换任务** · `Ctrl+Tab` 切换会话，`Ctrl+B` 收起侧栏。Vim、tmux 等程序使用备用屏幕时，按 `Ctrl+Shift+B` 操作侧栏，保留远端的 `Ctrl+B`。
5. **授权外部 Agent** · 点击连接库搜索框左侧的 MCP 图标，启用服务器并查看「配置指南」。可以让 Agent 用连接名或主机地址的一部分申请授权，也可以右键主机卡片选择「Agent 控制」。配对后可在独立 Bash 终端中观看命令和输出，随时暂停、接管或停止。参阅 [MCP 配置与授权](docs/usage.md#agent-终端)。

<details>
<summary>查看命令侧栏</summary>

![命令侧栏按置顶和最近使用分组](docs/images/commands.png)

</details>

**数据安全** · 保存的密码和私钥口令使用 Windows DPAPI 保护。命令历史、连接地址和目录收藏保存在本地，可能包含敏感信息。请避免把密钥或令牌直接写进命令。参阅[使用指南](docs/usage.md)和[安全说明](SECURITY.md)。

## 从源码构建

在 Windows x64 上安装 Rust MSVC 工具链、Visual Studio C++ 生成工具与 Windows SDK。当前验证使用 Rust 1.99.1。首次构建需要下载 `Cargo.lock` 锁定的依赖。

```powershell
cargo run --locked
# 构建优化版本，输出 target/release/rusth.exe 和 rusth-mcp.exe
cargo build --release --locked
```

当前仅面向 Windows x64，界面语言为简体中文。复杂 Shell 命令与符号链接可能影响目录跟随，优先使用支持 OSC 7 的 Shell。遇到问题时，请先移除敏感信息，再[提交可复现的示例](https://github.com/jyungit/Rusth/issues/new/choose)。

[贡献指南](CONTRIBUTING.md) · [测试与 WSL 联调](docs/testing.md) · [更新记录](CHANGELOG.md) · [发布流程](docs/releasing.md)

## 许可

Rusth 自有代码使用 [MIT 许可证](LICENSE)。GPUI、Alacritty、Lucide 和其他第三方组件保留各自的许可证，详见[第三方说明](THIRD_PARTY.md)。
