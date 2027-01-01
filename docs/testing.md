# 测试 Rusth

在 Windows x64 上准备[开发环境](../CONTRIBUTING.md)。普通测试和本机联调均使用临时数据。请勿把测试目录、日志或未脱敏截图放进仓库。

## 常规检查

```powershell
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

常规测试包括连接库、指纹核对、凭据保护、本地 SSH/SFTP 往返、终端和文件操作。原生桌面测试默认跳过。有交互式 Windows 桌面时，可单独运行隔离桌面上的三项测试。以下命令排除了会向真实桌面复制文件的用例。

```powershell
cargo test --locked --package rusth --bin rusth -- --ignored --skip live_desktop_stays_responsive_during_source_download --test-threads=1
```

## 窗口回归

```powershell
pwsh -NoProfile -File tools/smoke.ps1
```

脚本在 `target/smoke-*` 下生成独立配置、测试文件和 GPUI 实际渲染的截图。模拟服务仅监听 `127.0.0.1`，会接受测试密码和任意公钥，仅供本机测试。检查覆盖连接库的网格与列表、图标首次绘制、窄窗口下的表单校验、SSH 延迟详情的打开与关闭、延迟标签在光标占位或进入备用屏幕时隐藏、空间恢复后重新显示、侧栏显隐时的终端边距和圆角、MCP 多个候选连接的选择与授权、菜单、行内重命名、标签连接状态、传输进度、删除倒计时与撤销、主题、多标签切换、单击与双击返回上级、长路径折叠、传输失败提示的关闭与重试、覆盖确认和通过文件菜单查看历史记录、跟随目录、加载失败重试，以及窄侧栏中 Ctrl/Shift 多选和任务面板。

性能页使用固定的双显卡、双 SSD 数据，在五套主题和 288 至 620 像素侧栏宽度下检查导航位置、工具区底色、信息行对齐与留白、卡片选中与悬浮颜色、设备选择和键盘操作。截图文件名以 `performance-` 开头，其中 `performance-narrow-paused.png` 展示长用户名和长系统名称在最窄侧栏下的暂停状态。

## WSL 2 与 OpenSSH

需要 Windows OpenSSH 客户端、Python 3.10+ 和 WSL 2。脚本默认使用 `Ubuntu`。在专用的 Ubuntu 测试发行版中安装 `openssh-server`、`openssh-sftp-server`、`python3`、`vim`、`tmux`、`htop` 和 `procps`。动画采样还需要 `pv`。补全测试需要 `git`、`systemctl` 和 Ubuntu 的 `apt-daily.service` 单元文件。测试 Zsh 时另需 `zsh`。

```powershell
# 仅检查临时服务和回环连接
python -X utf8 tools/wsl-test.py --probe
# 分别在 Bash 和 Zsh 下检验 Shell 集成的「自动」和「仅检测」
python -X utf8 tools/wsl-test.py --completion auto
python -X utf8 tools/wsl-test.py --completion detect
python -X utf8 tools/wsl-test.py --completion auto --zsh /bin/zsh
python -X utf8 tools/wsl-test.py --completion detect --zsh /bin/zsh
# 验证 MCP 按主机授权、未授权主机配对、多主机会话隔离、断线恢复、脚本与输出分页、目录传输、暂停接管及关闭服务器
python -X utf8 tools/wsl-test.py --agent
# 测试 GPUI 客户端、真实 SSH 与 SFTP，并采样传输动画
python -X utf8 tools/wsl-test.py --distro Ubuntu --motion
# 恢复不带 smoke 功能的常规调试程序
cargo build --locked
```

`tools/wsl-server.py` 以 WSL root 权限启动独立 sshd，绑定回环地址的随机端口，创建临时非特权用户和一次性密钥。脚本结束时清理账号、临时家目录、密钥和监听。Windows 侧的隔离配置、往返样本、日志与截图保留在 `target/wsl-*`。脚本不改系统 sshd 配置。

真实会话还会检查目录缓存与后台更新、前进后退、取消和迟到响应、筛选后批量下载和删除、整批撤销、传输失败重试与覆盖确认、清空任务记录、覆盖上传后的文件内容和权限。

默认 WSL 回归会在两个真实 SSH 会话间切换性能页，检查自动采样、暂停、刷新、收起侧栏以及每个会话独立的设备选择。同时对照终端画面和命令历史，确认采集没有干扰交互式会话。WSL 暴露的 GPU、温度、内存频率与 SMART 信息取决于测试环境。

`--completion` 独立运行。脚本在同一临时服务建立两个连接，验证历史、置顶和删除操作隔离，检查设置开关及持久化、回显、逐词和整行接受、原生 Tab、密码提示、候选列表的键鼠操作、中文及带空格的路径、换行和输入法组词事件。测试会在临时家目录创建 Git 仓库，实际查询分支、服务和 SFTP 目录。Docker 使用只接受预期查询的替身，模拟容器名、无效结果和迟到响应，无需访问 Docker 守护进程。截图文件名以 `completion-` 开头。

`--motion` 只给测试服务的 SFTP 管道限速。测试采样侧栏任务进度条的实际填充宽度，验证上传与下载进度向前推进，并确认减少动画时不会继续插值。GPUI 采样不衡量显示器帧率。额外的 pi 离线输入用例可传 `--pi-cli` 与 `--node`，分别指向本地的 pi CLI bundle 和 Linux x64 Node 可执行文件。二者均使用 Windows 路径。

窗口回归和 WSL 驱动共用调试程序，请顺序运行。Windows Hello、输入法候选窗、多种 DPI 和真实资源管理器拖放需要另行手动验证。
