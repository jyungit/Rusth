//! Small, deterministic suggestions for common admin commands. Only extend
//! the current word. Quoting and completion scripts stay with the shell.
use super::{offer, Candidate, MAX_CANDIDATES};

type Options = &'static [(&'static str, &'static str)];

const COMMANDS: Options = &[
    ("git", "版本控制"),
    ("docker", "容器管理"),
    ("systemctl", "系统服务"),
    ("journalctl", "系统日志"),
    ("kubectl", "集群管理"),
    ("ssh", "远程登录"),
    ("scp", "文件复制"),
    ("rsync", "同步文件"),
    ("curl", "网络请求"),
    ("cd", "切换目录"),
    ("ls", "列出文件"),
    ("cat", "查看文件"),
    ("tail", "文件末尾"),
    ("head", "文件开头"),
    ("less", "分页查看"),
    ("grep", "匹配文本"),
    ("find", "查找文件"),
    ("tar", "归档文件"),
    ("du", "目录大小"),
    ("df", "磁盘空间"),
    ("free", "内存使用"),
    ("htop", "进程监视"),
    ("ps", "进程列表"),
    ("pwd", "当前目录"),
    ("tmux", "终端复用"),
    ("vim", "编辑文件"),
    ("nano", "编辑文件"),
    ("python3", "运行 Python"),
    ("sudo", "切换用户执行"),
    ("nginx", "Web 服务"),
];

const GIT: Options = &[
    ("status", "工作区状态"),
    ("checkout", "检出分支或文件"),
    ("switch", "切换分支"),
    ("branch", "分支管理"),
    ("pull", "拉取并整合"),
    ("push", "推送提交"),
    ("fetch", "获取远端更新"),
    ("log", "提交历史"),
    ("diff", "查看改动"),
    ("add", "暂存文件"),
    ("commit", "提交改动"),
    ("clone", "克隆仓库"),
    ("stash", "暂存工作区"),
    ("merge", "合并分支"),
    ("remote", "远端仓库"),
    ("show", "查看对象"),
    ("tag", "标签管理"),
    ("rebase", "变基"),
    ("restore", "恢复文件"),
    ("cherry-pick", "应用指定提交"),
];

const DOCKER: Options = &[
    ("compose", "多容器应用"),
    ("ps", "容器列表"),
    ("logs", "容器日志"),
    ("exec", "在容器中执行"),
    ("images", "镜像列表"),
    ("inspect", "对象详情"),
    ("stats", "资源使用"),
    ("restart", "重启容器"),
    ("start", "启动容器"),
    ("stop", "停止容器"),
    ("pull", "拉取镜像"),
    ("build", "构建镜像"),
    ("run", "创建并启动"),
    ("network", "网络管理"),
    ("volume", "卷管理"),
    ("container", "容器管理"),
    ("info", "系统信息"),
    ("version", "版本信息"),
];

const COMPOSE: Options = &[
    ("up", "创建并启动服务"),
    ("ps", "列出服务"),
    ("logs", "服务日志"),
    ("restart", "重启服务"),
    ("start", "启动服务"),
    ("stop", "停止服务"),
    ("exec", "在服务中执行"),
    ("down", "停止并移除"),
    ("pull", "拉取镜像"),
    ("config", "查看配置"),
    ("build", "构建服务"),
];

const SYSTEMCTL: Options = &[
    ("status", "服务状态"),
    ("restart", "重启服务"),
    ("reload", "重载配置"),
    ("start", "启动服务"),
    ("stop", "停止服务"),
    ("enable", "开机启动"),
    ("disable", "禁用自启动"),
    ("list-units", "已加载的单元"),
    ("list-unit-files", "所有单元文件"),
    ("daemon-reload", "重读单元文件"),
    ("is-active", "检查运行状态"),
    ("is-enabled", "检查启动状态"),
    ("show", "查看属性"),
    ("cat", "查看单元配置"),
    ("--user", "用户服务"),
];

fn options(context: &[&str]) -> Options {
    match context {
        [] => COMMANDS,
        ["git"] => GIT,
        ["git", "log"] => &[
            ("--oneline", "单行摘要"),
            ("--graph", "分支图"),
            ("--decorate", "显示引用"),
            ("--all", "所有引用"),
            ("--stat", "变更统计"),
            ("-n", "限制条数"),
        ],
        ["git", "status"] => &[
            ("--short", "精简格式"),
            ("--branch", "显示分支"),
            ("--porcelain", "便于脚本读取"),
        ],
        ["git", "diff"] => &[
            ("--staged", "已暂存改动"),
            ("--stat", "变更统计"),
            ("--name-only", "仅显示文件名"),
            ("--cached", "已暂存改动"),
        ],
        ["git", "branch"] => &[
            ("--all", "所有分支"),
            ("--remotes", "远端分支"),
            ("--show-current", "当前分支"),
        ],
        ["git", "commit"] => &[
            ("-m", "提交说明"),
            ("--message", "提交说明"),
            ("--amend", "修改上次提交"),
        ],
        ["git", "pull"] => &[("--rebase", "变基整合"), ("--ff-only", "仅允许快进")],
        ["git", "push"] => &[("--set-upstream", "关联上游"), ("--tags", "推送标签")],
        ["docker"] => DOCKER,
        ["docker", "compose"] => COMPOSE,
        ["docker", "logs"] | ["docker", "compose", "logs"] => &[
            ("--follow", "持续跟踪"),
            ("--tail", "末尾行数"),
            ("--since", "开始时间"),
            ("--timestamps", "显示时间戳"),
            ("-f", "持续跟踪"),
        ],
        ["docker", "ps"] | ["docker", "compose", "ps"] => &[
            ("--all", "包括已停止"),
            ("--quiet", "仅显示 ID"),
            ("--format", "输出格式"),
            ("-a", "包括已停止"),
        ],
        ["docker", "compose", "up"] => &[
            ("-d", "后台启动"),
            ("--detach", "后台启动"),
            ("--build", "启动前构建"),
            ("--no-deps", "跳过依赖"),
        ],
        ["systemctl"] | ["systemctl", "--user"] => SYSTEMCTL,
        ["systemctl", "status"] => &[("--no-pager", "禁用分页"), ("--full", "显示完整内容")],
        ["journalctl"] => &[
            ("-u", "指定服务"),
            ("-f", "持续跟踪"),
            ("-n", "末尾行数"),
            ("--since", "开始时间"),
            ("--until", "结束时间"),
            ("--no-pager", "禁用分页"),
            ("--unit", "指定服务"),
            ("--follow", "持续跟踪"),
        ],
        ["kubectl"] => &[
            ("get", "查询资源"),
            ("describe", "资源详情"),
            ("logs", "容器日志"),
            ("exec", "进入容器"),
            ("config", "集群配置"),
            ("rollout", "发布管理"),
        ],
        ["kubectl", "get"] => &[
            ("pods", "容器组"),
            ("services", "服务"),
            ("deployments", "部署"),
            ("nodes", "节点"),
            ("namespaces", "命名空间"),
        ],
        ["ls"] => &[
            ("-la", "详细列表含隐藏项"),
            ("-lah", "易读文件大小"),
            ("-l", "详细列表"),
            ("--all", "包含隐藏项"),
        ],
        ["tail"] => &[
            ("-f", "持续跟踪"),
            ("-n", "末尾行数"),
            ("--follow", "持续跟踪"),
        ],
        _ => &[],
    }
}

pub(super) fn suggest(prefix: &str, items: &mut Vec<Candidate>) {
    let (before, fragment) = prefix.split_at(prefix.rfind(' ').map_or(0, |i| i + 1));
    let mut tokens = before.split_ascii_whitespace().collect::<Vec<_>>();
    if tokens.first() == Some(&"sudo") {
        tokens.remove(0);
    }
    if tokens.is_empty() && fragment.is_empty() {
        return;
    }
    let mut context = tokens.as_slice();
    // Recognize repeated flags, without suggesting an already present one.
    while context
        .last()
        .is_some_and(|v| v.starts_with('-') && *v != "--user")
    {
        context = &context[..context.len() - 1];
    }
    for &(name, label) in options(context) {
        if items.len() == MAX_CANDIDATES {
            break;
        }
        if name.starts_with(fragment)
            && (fragment.starts_with('-') || !name.starts_with('-'))
            && !tokens.contains(&name)
        {
            offer(items, prefix, format!("{before}{name}"), label);
        }
    }
}
