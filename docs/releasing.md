# 发布 Rusth

## 首次公开前

- 确认代码、图标和截图的授权范围，检查 [LICENSE](../LICENSE)、[第三方说明](../THIRD_PARTY.md) 和生成的依赖声明。
- 使用 `git status --short --untracked-files=all` 和 `git diff --cached` 审核待提交文件。检查 Git 提交邮箱、工作路径、连接资料和截图。请保留 `Cargo.lock`、`vendor/` 所需源码以及 `.github/`。
- [项目仓库](https://github.com/jyungit/Rusth) 的 About 可填写 `Native SSH terminal and SFTP file manager for Windows, built with Rust and GPUI.`。可选 topics 包括 `ssh`、`sftp`、`terminal`、`windows`、`rust`、`gpui`。
- 在仓库的 Settings → Advanced Security 中启用 [Private vulnerability reporting](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/configure-vulnerability-reporting/configure-for-a-repository)。根据团队情况设置默认分支和 `v*` 标签的写入权限，确认 Actions 允许运行仓库工作流。

## 版本与打包

1. 修改根目录 `Cargo.toml` 的 `workspace.package.version`，使用 `X.Y.Z` 三段版本号。执行 `cargo check --workspace` 更新锁文件并检查变更。窗口、Windows 文件属性、安装程序和文件名读取同一版本。
2. 更新 [CHANGELOG.md](../CHANGELOG.md) 并将面向用户的说明写入 `docs/releases/vX.Y.Z.md`，参见 [v0.1.0](releases/v0.1.0.md)。填写实际发布日期时请核对日期。
3. 按[测试说明](testing.md)验证，检查必要的截图。打包需要 PowerShell 7、Python 3.10+、Windows x64 MSVC Rust 和 NSIS 3。可以用 `-MakeNSIS` 指定本地 `makensis.exe`。

```powershell
pwsh -NoProfile -File tools/package.ps1 -Tag v0.1.0
python -X utf8 tools/verify-package.py dist/v0.1.0
```

打包脚本会重映射常见构建路径、按锁定版本生成第三方声明、构建 ZIP 与安装程序并生成 `SHA256SUMS.txt`。检查 `dist/v0.1.0/` 中的三个文件。校验值只对应同一次构建产物，勿混用本地和 CI 的文件。建议在干净的 Windows 用户环境下检查安装、首次启动和卸载。卸载保留用户配置。当前流程没有 Authenticode 签名步骤。

## GitHub Release 草稿

推送分支、创建 PR 或手动运行 [Windows 工作流](../.github/workflows/windows.yml) 会运行常规检查。准备好发布后，在已审核、已推送并通过检查的提交上创建对应标签。以下命令会将标签发送到 `origin`，请先核对 `git remote -v` 和 `git log -1`。

```powershell
git tag -a v0.1.0 -m "Rusth v0.1.0"
git push origin v0.1.0
```

推送版本标签后，工作流检查标签和版本号，打包并校验产物。独立的 `draft` 作业只下载产物、核对 SHA-256 并使用 [GitHub CLI](https://cli.github.com/manual/gh_release_create) 创建草稿。请在 Releases 中复核版本说明、ZIP、安装程序和校验文件，再手动发布。草稿发布前源码标签已经可见。若已有同名草稿，先检查草稿和失败日志，避免重复发布。
