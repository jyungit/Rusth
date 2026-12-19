# Security · 安全策略

## 私下报告 / Private reporting

请通过仓库的 **Security → Report a vulnerability** 私下报告安全问题。若未显示该入口，可在 [Issue](https://github.com/jyungit/Rusth/issues/new) 中只请求开通私密报告渠道，等待维护者回复。请勿在公开 Issue、PR 或附件中披露漏洞细节和真实数据。

Use **Security → Report a vulnerability**. If unavailable, request a private contact channel without disclosing details in public. Include the affected version, environment, impact, and a minimal reproduction using disposable data. Never include a real key, password, session log or server address.

请提供版本号或提交、Windows 版本、影响范围、最少复现步骤和使用虚构数据的示例。当前维护范围为默认分支和最近的公开版本。确认问题后，维护者会协调修复和披露时间。

## 数据与信任边界

- 首次连接或主机密钥变化时，通过独立的可信渠道核对指纹。无法确认时取消连接。
- 保存的密码和私钥口令使用 Windows DPAPI。能以同一 Windows 用户身份运行的进程可能读取这些数据。显示已保存凭据时会尝试 Windows Hello，在设备或策略不支持时可能回退至 DPAPI 并给出提示。
- 主机名、用户名、私钥路径、主机指纹、命令历史与收藏等信息可能以明文保存在 `%APPDATA%\Rusth`。本地编辑副本可能包含完整的远端文件。卸载程序保留这些数据。
- 在本地打开远程文件前请确认来源可信。提交截图前检查终端、标题栏、文件名、路径和通知。不要公开整个用户配置、测试目录或命令历史。
- MCP 默认关闭。来源和用途由客户端自报。授权允许按远端账号权限执行任意命令和读写远程文件，文件工具的覆盖提示不限制 Shell 的操作范围。远端输出、文件名和文件内容可能包含不可信指令或敏感信息。
- 标准模式下，右键开启 Agent 控制后首个精确指定该连接的本机客户端可直接接入。需要每次核对配对码时请选择严格模式。控制会话按主机隔离。意外断线后，原桥接进程可在恢复期内使用同一临时会话密钥重新连接。接管、停止或关闭 MCP 可撤销授权，已执行操作不会回滚。
- 仅向可信客户端分享必要的主机。自动化模式允许持有 `RUSTH_MCP_KEY` 的客户端直接连接选中的主机，会话持续到 Agent 释放或用户接管。请保护客户端配置和剪贴板，勿将凭据发送给 Agent。Rusth 保存验证公钥。怀疑泄露时在权限设置中撤销或重新生成凭据并保存。
- 自动化授权有效时，可信客户端可以在选定主机与本机任意目录之间传输文件，包括工作区外的文件，并可指定覆盖同名文件。本机读写使用 Rusth 进程的 Windows 权限，Agent 客户端内部的工作区限制不会自动应用。需要逐次核对本机传输时请选择严格模式。
- 长命令输出可能进入本机临时文件，下一条命令或授权结束时清理。
- 开发用 SSH 服务仅用于隔离的本地测试。运行从他人分支取得的构建脚本，尤其是以 WSL root 启动的联调脚本前，请先审阅代码。
