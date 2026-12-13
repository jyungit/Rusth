# 参与 Rusth 开发

欢迎用中文或英文提交 Issue 和 Pull Request。English and Chinese are welcome. Please remove hostnames, credentials and private terminal output from examples.

## 开发环境

使用 Windows x64、Rust MSVC、Visual Studio C++ 生成工具和 Windows SDK。SDK 需要包含资源编译器及 `fxc.exe`。CI 使用 Rust 1.99.1。需要相同环境时，可以在新的 PowerShell 窗口运行以下命令。

```powershell
$env:RUSTUP_TOOLCHAIN = '1.99.1-x86_64-pc-windows-msvc'
rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal --component rustfmt,clippy
$env:RUSTH_PROFILE = Join-Path $PWD 'target/dev-profile'
cargo run --locked
```

`RUSTH_PROFILE` 会隔离连接库、偏好与本地编辑目录。请使用测试主机和临时文件，尤其是在验证上传、删除或覆盖操作时。

## 代码位置

| 路径 | 负责内容 |
| --- | --- |
| `src/ui/`、`src/ui.rs` | GPUI 窗口、侧栏、菜单、动作和状态 |
| `src/terminal.rs`、`src/input.rs` | 终端网格、按键和文本输入 |
| `src/service.rs`、`crates/rusth-core/` | 异步任务、连接库、SSH 与 SFTP |
| `src/virtual_drag/`、`src/local_edits.rs` | Windows 拖放、远程文件本地编辑与回传 |
| `vendor/` | GPUI 的小范围兼容修改，来源与许可证见[第三方说明](THIRD_PARTY.md) |

## 提交改动

1. 从默认分支创建主题分支。描述当前行为、期望结果和复现方法。较大的界面或协议变更建议先开 Issue 讨论。
2. 让改动集中在一个问题上。修复缺陷时补充能覆盖该问题的测试，更新依赖时一起检查 `Cargo.lock` 和许可声明。
3. 运行下面的检查。涉及 GPUI、SSH 或 SFTP 的改动可参阅[窗口与 WSL 测试](docs/testing.md)。
4. 在 PR 中写清测试环境、结果与未覆盖的情况。界面变化请附脱敏截图。涉及安全漏洞请按[安全策略](SECURITY.md)私下报告。

```powershell
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

提交自有代码时，请确认你有权以项目的 [MIT 许可](LICENSE) 提供代码。引入第三方内容时保留授权与来源。参与讨论请遵守[行为准则](CODE_OF_CONDUCT.md)。
