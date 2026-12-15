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
- MCP 服务器默认关闭。启用后 Rusth 通过本地命名管道接收申请。来源和操作目的由客户端提供，请核对配对码和目标主机。授权绑定本次管道连接，客户端可用当前远程账户的权限执行命令、读取输出，操作范围不受目的文本限制。桥接程序不读取 SSH 登录凭据。远端命令打印的敏感信息仍可进入 Agent 会话，终端输出也可能包含不可信指令。接管或停止会撤销授权，无法收回已返回的数据。
- 开发用 SSH 服务仅用于隔离的本地测试。运行从他人分支取得的构建脚本，尤其是以 WSL root 启动的联调脚本前，请先审阅代码。
