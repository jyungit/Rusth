<p align="center">
  <img src="assets/rusth.svg" width="76" height="76" alt="Rusth">
</p>
<h1 align="center">Rusth</h1>
<p align="center">Windows 原生 SSH 终端与 SFTP 文件管理器</p>
<p align="center">
  <a href="https://github.com/jyungit/Rusth/releases/latest"><img src="https://img.shields.io/github/v/release/jyungit/Rusth?label=version&amp;color=c54c17" alt="最新正式版"></a>
  <a href="https://github.com/jyungit/Rusth/stargazers"><img src="https://img.shields.io/github/stars/jyungit/Rusth?style=flat&amp;label=stars&amp;color=c54c17" alt="GitHub 星标数"></a>
  <a href="https://github.com/jyungit/Rusth/releases"><img src="https://img.shields.io/github/downloads/jyungit/Rusth/total?label=downloads&amp;color=c54c17" alt="发布附件累计下载量"></a>
  <a href="#安装"><img src="https://img.shields.io/badge/Windows-x64-c54c17" alt="Windows x64"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-c54c17" alt="MIT 许可证"></a>
</p>
<p align="center">
  <a href="https://github.com/jyungit/Rusth/releases/latest"><strong>下载 Windows x64 版</strong></a> ·
  <a href="docs/usage.md">使用指南</a> ·
  <a href="CHANGELOG.md">更新记录</a> ·
  <a href="README.en.md">English</a>
</p>

在终端里 `cd` 到项目目录，右侧的 SFTP 文件列表就能跟着切换。运行脚本后，在命令下方查看执行结果和耗时，再到文件列表中按 `F5` 刷新，选中生成的 CSV 和 JSON 文件一起下载。

![Rusth 深色主题，Bash 显示报表脚本的执行结果和耗时，SFTP 侧栏已选中 report.csv 和 report.json](docs/images/bash.png)

Rusth 使用 Rust 和 GPUI 构建，通过 GPU 渲染终端。查看持续刷新的日志时，终端会将多条输出合并到一次重绘中。后台标签页继续接收输出，不会因此反复重绘当前窗口。

## 主题与命令分隔线

[v0.3.6](https://github.com/jyungit/Rusth/releases/tag/v0.3.6) 换用了石墨色「R」图标。在右上角的「设置 → 外观」中，可以选择午夜（近黑和长春花蓝）、墨松（炭黑和薄荷绿）、檀木（基于 Gruvbox Dark）或晨山（暖纸色和鼠尾草绿）。新配置默认使用檀木主题。

要使用截图中的**实线**，打开「设置 → 外观 → 命令分隔线」，选择「实线」。当 Shell 提供命令标记时，分隔线右端会显示执行结果和耗时。绿色 `✓` 表示退出码为 0，红色 `✕` 表示退出码非 0。把鼠标移到终端右侧的命令标记上，可以查看具体退出码。

<details>
<summary>查看灰色主题和实线分隔线设置</summary>

![Rusth 灰色主题，外观设置中的「主题」选中「灰色」，「命令分隔线」选中「实线」](docs/images/gray.png)

</details>

**看不到执行结果？** 每个连接的「Shell 集成」默认为「仅检测」，只识别已有的命令标记。使用 Bash 4.4 及以上版本或 Zsh 时，可在「新建连接」或「编辑连接」中选择「自动」，保存后重新连接。Rusth 会为当前会话临时添加标记，不修改 Shell 启动文件。详见[命令分隔线与 Shell 集成](docs/usage.md#命令分隔线与-shell-集成)。

## 安装

在 [GitHub Releases](https://github.com/jyungit/Rusth/releases/latest) 的 **Assets** 中选择一个 Windows x64 包。界面为简体中文，运行时无需安装 Rust、Node.js 或 WebView2。

| 下载文件 | 使用方式 |
| --- | --- |
| `Rusth-<版本>-windows-x64-Setup.exe` | 安装到当前用户，从开始菜单启动 |
| `Rusth-<版本>-windows-x64.zip` | 解压后运行 `rusth.exe`。请将 `rusth-mcp.exe` 保留在同一目录 |

Windows 构建未做代码签名。在下载目录打开 PowerShell，运行以下命令，将所选文件的哈希值与同一版本的 `SHA256SUMS.txt` 核对。

```powershell
Get-FileHash -Path .\Rusth-*-windows-x64* -Algorithm SHA256
```

## 从一次连接开始

1. **连接服务器**　按 `Ctrl+N` 新建连接，选择密码或私钥登录。首次连接或主机密钥变更时，先通过可信渠道向管理员核对指纹。
2. **同步目录**　文件列表默认跟随终端。若已关闭，可在「文件」页的 `…` 菜单中选择「跟随终端目录」。点击路径栏右侧的终端图标，则会让 Shell 切换到正在浏览的目录。目录跟随优先使用 OSC 7，复杂命令和符号链接可能影响路径识别。
3. **传输文件**　将本地文件拖入侧栏即可上传。按住 `Ctrl` 或 `Shift` 多选远程文件，用底部工具栏批量下载。在「任务」中查看进度或重试失败的传输。右键可在本地打开文件，编辑后回传。批量删除时，可在倒计时结束前撤销整批操作。
4. **复用命令**　在「命令」页单击命令，只会将它插入终端，方便先修改参数。要直接执行单行命令，悬停后点击 `↵`。右键可置顶常用命令，点击终端右侧的标记可跳回对应的输出。

![Rusth 浅色主题，左侧终端检查报表内容，右侧命令页显示置顶命令、最近使用的命令和发送按钮](docs/images/commands.png)

用 `Ctrl+Tab` 切换会话，`Ctrl+B` 收起或展开侧栏。Vim、tmux 等程序使用备用屏幕时，`Ctrl+B` 会交给远端程序，改用 `Ctrl+Shift+B` 切换侧栏。更多操作见[快捷键与文件管理](docs/usage.md#常用操作)。

## 让 Agent 操作终端（可选）

Rusth 的本地 MCP 服务器默认关闭。SSH 登录由 Rusth 完成，无需把密码或私钥发给 Agent。

1. 点击连接库搜索框左侧的 MCP 图标，勾选「启用 MCP 服务器」。打开「配置指南」，按提示在客户端中配置 `rusth-mcp.exe`。
2. 告诉 Agent「通过 Rusth 连接 WSL Ubuntu，查看当前目录，完成后释放授权」。把 `WSL Ubuntu` 换成已保存的连接名称或部分主机地址。也可以右键主机卡片，选择「Agent 控制」。
3. 标准模式下，手动开启「Agent 控制」后精确指定主机即可接入。出现授权申请时请核对目标和配对码。需要无人值守部署时，在「MCP → 权限设置」选择自动化模式，为可信客户端选定主机。Agent 自行指定本机和远端路径，换目录无需确认。
4. 可以同时操作多台主机、执行多行脚本、分页查看完整输出、上传目录和下载文件。在 Agent 标签页可暂停、接管、取消传输或停止。

**只授权可信客户端。** 获准的 Agent 可以用远端账号的权限执行多条命令并读取输出，申请中填写的用途不会限制实际权限。详见 [MCP 配置与授权](docs/usage.md#agent-终端)。

## 本地数据与安全

安装版和免安装版默认共用 `%APPDATA%\Rusth`。保存的密码和私钥口令由 Windows DPAPI 保护。连接信息、命令历史和目录收藏可能以明文保存在本机，卸载后仍会保留。避免在命令中写入密钥或令牌。参阅[本地数据与隔离试用](docs/usage.md#本地数据)和[安全说明](SECURITY.md)。

## 从源码构建

在 Windows x64 上安装 Rust MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK。已使用 Rust 1.99.1 验证。首次构建需要下载 `Cargo.lock` 锁定的依赖。

```powershell
# 启动开发版
cargo run --locked
# 在 target/release/ 下生成 rusth.exe 和 rusth-mcp.exe
cargo build --release --locked
```

[贡献指南](CONTRIBUTING.md) · [测试与 WSL 联调](docs/testing.md) · [发布流程](docs/releasing.md) · [反馈问题](https://github.com/jyungit/Rusth/issues/new/choose)

## 许可

Rusth 自有代码使用 [MIT 许可证](LICENSE)。GPUI、Alacritty、Lucide 和其他第三方组件保留各自的许可证，详见[第三方说明](THIRD_PARTY.md)。
