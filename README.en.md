<p align="center">
  <img src="assets/rusth.svg" width="76" height="76" alt="Rusth">
</p>
<h1 align="center">Rusth</h1>
<p align="center">Native SSH terminal and SFTP file manager for Windows</p>
<p align="center">
  <a href="https://github.com/jyungit/Rusth/releases/latest"><img src="https://img.shields.io/github/v/release/jyungit/Rusth?label=version&amp;color=c54c17" alt="Latest release"></a>
  <a href="https://github.com/jyungit/Rusth/stargazers"><img src="https://img.shields.io/github/stars/jyungit/Rusth?style=flat&amp;label=stars&amp;color=c54c17" alt="GitHub stars"></a>
  <a href="https://github.com/jyungit/Rusth/releases"><img src="https://img.shields.io/github/downloads/jyungit/Rusth/total?label=downloads&amp;color=c54c17" alt="Total release asset downloads"></a>
  <a href="#get-started"><img src="https://img.shields.io/badge/Windows-x64-c54c17" alt="Windows x64"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-c54c17" alt="MIT license"></a>
</p>
<p align="center">
  <a href="https://github.com/jyungit/Rusth/releases/latest"><strong>Download for Windows x64</strong></a> ·
  <a href="docs/usage.md">User guide (Chinese)</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="README.md">简体中文</a>
</p>

When you `cd` into a project, Rusth’s SFTP sidebar can follow your shell. Run a script and check its exit status and elapsed time below the output. Press `F5` in the file list to refresh, then select the CSV and JSON reports to download them together.

![Rusth in dark mode with the script’s exit status and elapsed time in Bash and both report.csv and report.json selected in the SFTP sidebar](docs/images/bash.png)

Built with Rust and GPUI, Rusth uses GPU rendering and batches terminal output into fewer redraws when you tail a busy log. Background tabs keep receiving output without triggering redraws of the active window.

## Themes and command dividers

[v0.3.6](https://github.com/jyungit/Rusth/releases/tag/v0.3.6) introduces a graphite “R” icon. Open Settings → Appearance (设置 → 外观) in the upper right to choose Midnight (near-black and periwinkle blue), Dark Pine (charcoal and mint), Sandalwood (based on Gruvbox Dark) or Morning Mountain (warm paper and sage). New profiles default to Sandalwood.

The screenshots use **solid command dividers** (命令分隔线 → 实线). When the shell sends command markers, the right end of each divider shows the result and elapsed time. A green `✓` means the command exited with code 0. A red `✕` means a nonzero exit code. Hover over a marker on the right edge of the terminal to see the exact code.

<details>
<summary>View the Gray theme and solid divider settings</summary>

![Rusth with Gray selected under Theme and Solid selected under Command dividers in the Appearance menu](docs/images/gray.png)

</details>

**Missing exit status?** Each connection defaults to Detect only (仅检测), which reads existing shell markers. For Bash 4.4 or later and Zsh, set Shell integration (Shell 集成) to Automatic (自动) when creating or editing the connection. Save and reconnect. Rusth adds markers for that session without changing your shell startup files. See [command dividers and shell integration](docs/usage.md#命令分隔线与-shell-集成).

## Get started

Choose a Windows x64 package under **Assets** on [GitHub Releases](https://github.com/jyungit/Rusth/releases/latest). The interface is in Simplified Chinese. You can run Rusth without installing Rust, Node.js or WebView2.

| Download | How to run it |
| --- | --- |
| `Rusth-<version>-windows-x64-Setup.exe` | Install for the current user and launch Rusth from the Start menu. |
| `Rusth-<version>-windows-x64.zip` | Extract the archive and run `rusth.exe`. Keep `rusth-mcp.exe` beside it. |

Windows builds are unsigned. Run this command in PowerShell from your download folder and compare the hash of your file with `SHA256SUMS.txt` from the same release.

```powershell
Get-FileHash -Path .\Rusth-*-windows-x64* -Algorithm SHA256
```

## Your first session

1. **Connect.** Press `Ctrl+N` and choose password or private key authentication. On first connection or after a host key change, verify the fingerprint with the server administrator over a trusted channel.
2. **Sync directories.** The file list follows the shell by default. To turn tracking back on, open `…` in Files (文件) and choose 跟随终端目录. To go the other way, click the terminal icon beside the path to move the shell to the folder you’re browsing. Tracking works best with OSC 7. Complex commands and symlinks can affect path detection.
3. **Transfer files.** Drag local files into the sidebar to upload. Use `Ctrl` or `Shift` to select multiple remote files and download them from the bottom toolbar. Open Tasks (任务) to check progress or retry a failed transfer. To edit a file, right-click it, open it locally and upload your changes. You can undo a batch deletion until the countdown ends.
4. **Reuse commands.** In Commands (命令), click a command to insert it for editing. To run a single-line command immediately, hover over it and click `↵`. Right-click to pin a command. Click a marker on the right edge of the terminal to jump back to earlier output.

![Rusth in light mode with the report open in the terminal and pinned commands, recent commands and the send button in the sidebar](docs/images/commands.png)

Press `Ctrl+Tab` to switch sessions and `Ctrl+B` to toggle the sidebar. When Vim or tmux uses the alternate screen, Rusth passes `Ctrl+B` through to the remote program. Use `Ctrl+Shift+B` for the sidebar instead. See [shortcuts and file management](docs/usage.md#常用操作).

## Give an agent terminal access (optional)

The local MCP server is disabled by default. Rusth handles SSH login, so you can keep passwords and private keys out of the agent conversation.

1. Click the MCP icon beside the connection search box and check 启用 MCP 服务器. Open the setup guide (配置指南) to configure `rusth-mcp.exe` as a local stdio server in your client.
2. Ask your agent to “Connect to WSL Ubuntu through Rusth, show the working directory, then release access.” Replace `WSL Ubuntu` with a saved connection name or part of a host address. You can also right-click a host card and select Agent 控制.
3. In Standard mode an exact request for a host you opened for agent control can connect immediately. When prompted, verify the target and pairing ID. For unattended tasks, choose Automation in MCP → 权限设置, pair a trusted client and select hosts. The agent chooses local and remote paths for each transfer without folder prompts.
4. Use independent sessions for multiple hosts, run Bash scripts, page through command output and transfer files or directories. The agent tab lets you pause, take over, cancel transfers or stop the agent.

**Only approve clients you trust.** An authorized agent can run multiple commands as the remote user and read their output. The stated purpose does not restrict those permissions. See [MCP setup and authorization](docs/usage.md#agent-终端).

## Local data and security

Both packages use `%APPDATA%\Rusth` by default. Windows DPAPI protects saved passwords and private key passphrases. Connection details, command history and favorite directories may be stored in plain text and survive uninstalling the app. Keep secrets out of commands. See [local data and isolated profiles](docs/usage.md#本地数据) and [security and private reporting](SECURITY.md).

## Build on Windows

Install the Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK on Windows x64. Tested with Rust 1.99.1. The first build downloads the dependencies pinned in `Cargo.lock`.

```powershell
# Run the development build
cargo run --locked
# Build rusth.exe and rusth-mcp.exe in target/release/
cargo build --release --locked
```

[Contributing](CONTRIBUTING.md) · [Tests and WSL integration](docs/testing.md) · [Release process](docs/releasing.md) · [Report an issue](https://github.com/jyungit/Rusth/issues/new/choose)

## License

Rusth’s own code is [MIT licensed](LICENSE). GPUI, Alacritty, Lucide and other dependencies retain their respective licenses. See [third-party notices](THIRD_PARTY.md).
