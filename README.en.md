# Rusth

[简体中文](README.md) · Windows x64 · Rust + GPUI · [MIT](LICENSE)

Rusth is a high-performance SSH client for Windows with GPU-accelerated terminal rendering and a built-in SFTP browser. When you tail a busy log, Rusth batches incoming output into fewer redraws. Background tabs keep receiving output without making the active window repaint.

Change directories in the shell and the file browser can follow. Open a remote file locally, edit it and send it back without leaving the session.

![Bash and the SFTP browser connected to Ubuntu under WSL](docs/images/bash.png)

## Get started

Choose `Rusth-<version>-windows-x64-Setup.exe` or extract the ZIP under [Releases](https://github.com/jyungit/Rusth/releases/latest) → **Assets**. The app uses Simplified Chinese and stores settings in the Windows user profile. Windows builds are unsigned. Check the download against `SHA256SUMS.txt` with `Get-FileHash -Algorithm SHA256`.

- Press **Ctrl+N** to connect with a password or private key. Confirm the host fingerprint with the server administrator before accepting it.
- Drag a local file into **文件** to upload it. Right-click remote files for downloads and permissions. Shell directory tracking works best with OSC 7.
- In **命令**, click a command to insert it or use the send button to run it. Click a marker along the terminal edge to revisit earlier output.
- **Ctrl+Tab** changes sessions. **Ctrl+B** toggles the sidebar. Use **Ctrl+Shift+B** while tmux or Vim owns the alternate screen.

Click the MCP icon beside the connection search box to enable the local server. Open **配置指南** to configure `rusth-mcp.exe` as a stdio MCP server. Ask your agent to request access using part of a connection name, hostname or IP address or right-click a host card and choose **Agent 控制**. Compare the pairing ID before approving shell access. The separate Bash terminal shows live output and supports pause, takeover and stop. See the [setup guide](docs/usage.md#agent-终端).

Saved credentials use Windows DPAPI. Command history and connection details are stored locally in readable form. Avoid putting secrets in commands. See [security and private reporting](SECURITY.md).

## Build on Windows

Install the Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Tested with Rust 1.99.1 on x64. Run `cargo run --locked` for development or `cargo build --release --locked` for an optimized binary in `target/release/`.

[Issues](https://github.com/jyungit/Rusth/issues/new/choose) and contributions in English and Chinese are welcome. [Contributing](CONTRIBUTING.md) · [Tests](docs/testing.md) · [Release notes](CHANGELOG.md) · [Third-party licenses](THIRD_PARTY.md)
