use super::{history_matches, next_word, GridSize, Input, Keystroke, Prefs, Terminal};
use crate::service::{Lookup, Suggestions};
use crate::ui::theme::DARK;
use rusth_core::ssh::NameQuery;

const PS1: &str = "\x1b]133;A\x07server\r\nλ \x1b]133;B\x07";

fn feed(t: &mut Terminal, data: &str) {
    t.write(data.as_bytes(), &Prefs::default(), DARK);
}

fn session(prompt: &str) -> Terminal {
    let mut t = Terminal::new();
    t.online = true;
    t.prediction.enable(true);
    feed(&mut t, prompt);
    t
}

fn predict<'a>(t: &'a mut Terminal, command: &str) -> Option<&'a str> {
    let mut prefs = Prefs::default();
    prefs.record("test", "/", command.into());
    t.update_prediction(
        super::Sources {
            history: prefs.history("test"),
            cwd: "/",
            home: "/",
            cached: &|_| None,
        },
        true,
    );
    t.prediction.suffix()
}

fn key(t: &mut Terminal, name: &'static str) -> bool {
    t.prediction_key(&Keystroke::parse(name).unwrap())
}

#[test]
fn rapid_typing_never_accepts_an_earlier_echo_or_repeats_input() {
    for prompt in ["root@host:~# ", PS1] {
        let mut t = session(prompt);
        let command = "echo 测试 Rusth";
        t.input("echo ");
        feed(&mut t, "echo ");
        assert_eq!(predict(&mut t, command), Some("测试 Rusth"));
        t.input("测试");
        assert!(!key(&mut t, "right"));
        feed(&mut t, "测");
        assert_eq!(predict(&mut t, command), None);
        feed(&mut t, "试");
        assert_eq!(predict(&mut t, command), Some(" Rusth"));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        t.writer = Some(tx);
        assert!(key(&mut t, "right"));
        assert!(!key(&mut t, "right"));
        assert!(matches!(rx.try_recv(), Ok(Input::Bytes(b)) if b == b" Rusth"));
        assert!(rx.try_recv().is_err());
        t.input("\r");
        feed(&mut t, " Rusth\r\n");
        assert_eq!(t.completed.as_deref(), Some(command));
    }
}

#[test]
fn same_length_edit_keeps_stale_text_out_and_readline_redraw_survives() {
    let mut t = session(PS1);
    t.input("echx");
    feed(&mut t, "\r\x1b[K\r\x1b]133;A\x07λ \x1b]133;B\x07echx");
    t.input("\x7f");
    t.input("o");
    assert_eq!(predict(&mut t, "echx should not match"), None);
    feed(&mut t, "\x08\x1b[K");
    assert_eq!(predict(&mut t, "echo fixed"), None);
    feed(&mut t, "o");
    assert_eq!(predict(&mut t, "echo fixed"), Some(" fixed"));
}

#[test]
fn plain_and_marked_prompts_keep_native_controls_and_hide_transient_state() {
    for prompt in ["$ ", PS1] {
        let mut t = session(prompt);
        t.input("echo");
        feed(&mut t, "echo");
        let command = "echo hello";
        assert_eq!(predict(&mut t, command), Some(" hello"));
        for k in ["up", "down", "tab", "enter", "alt-right", "shift-right"] {
            assert!(!key(&mut t, k));
        }
        t.composition = "文".into();
        assert!(!key(&mut t, "right"));
        assert_eq!(predict(&mut t, command), None);
        t.composition.clear();
        assert_eq!(predict(&mut t, command), Some(" hello"));
        t.select_all();
        assert!(!t.selection().unwrap().contains("hello"));
        assert_eq!(predict(&mut t, command), None);
        t.term.selection = None;
        assert_eq!(predict(&mut t, command), Some(" hello"));
        assert!(key(&mut t, "escape"));
        assert!(!key(&mut t, "escape"));
        assert_eq!(predict(&mut t, command), None);
        t.input(" ");
        feed(&mut t, " ");
        assert_eq!(predict(&mut t, command), Some("hello"));
        feed(&mut t, "\x1b[90mremote\x1b[0m\x1b[6D");
        assert!(!key(&mut t, "right"));
        assert_eq!(predict(&mut t, command), None);
    }
}

#[test]
fn ignores_repls_hidden_text_passwords_and_non_shell_screens() {
    for prompt in [
        "Password: ",
        ">>> ",
        "mysql> ",
        "100% ",
        "> ",
        "debug> ",
        "\x1b[?1049h$ ",
        "\x1b[?1000h$ ",
        "\x1b[?25l$ ",
        "\x1b]133;C\x07$ ",
    ] {
        let mut t = session(prompt);
        t.input("echo");
        feed(&mut t, "echo");
        assert_eq!(predict(&mut t, "echo hello"), None, "{prompt:?}");
    }
    let mut t = session("$ ");
    t.input("echo");
    feed(&mut t, "\x1b[8mecho");
    assert_eq!(predict(&mut t, "echo invisible"), None);
}

#[test]
fn history_ranking_scopes_and_unsafe_text() {
    let mut prefs = Prefs::default();
    prefs.record("a", "/", "git log".into()).unwrap().favorite = true;
    prefs.record("a", "/repo", "git status".into());
    prefs.record("a", "/", "git checkout".into());
    prefs.record("b", "/", "git other".into());
    for bad in [
        "git unsafe\targument",
        "git \nnext",
        "git key --token=123",
        "git https://admin:pass@server",
        "git \u{202e}hidden",
    ] {
        prefs.record("a", "/", bad.into());
    }
    let matches = history_matches("git ", prefs.history("a"), "/repo");
    assert_eq!(
        matches
            .iter()
            .map(|c| c.command.as_str())
            .collect::<Vec<_>>(),
        ["git log", "git status", "git checkout"]
    );
    assert!(history_matches("git log", prefs.history("a"), "/repo").is_empty());
}

#[test]
fn wrapping_and_trailing_spaces_use_terminal_cells() {
    let mut t = session("host$ ");
    t.resize_grid(GridSize(12, 6));
    t.input("echo  中文  ");
    feed(&mut t, "echo  中文  ");
    assert_eq!(predict(&mut t, "echo  中文  目录"), Some("目录"));
    t.prediction.enable(false);
    assert_eq!(t.prediction.suffix(), None);
    assert!(!key(&mut t, "right"));
}

#[test]
fn word_acceptance_includes_only_leading_separators() {
    assert_eq!(next_word("", "    世界 more"), "    世界");
    assert_eq!(next_word("do", "cker compose"), "cker");
    assert_eq!(next_word("docker compose up", " -d"), " -d");
    assert_eq!(next_word("cat 中", "文\\ 目录/file more"), "文\\ 目录/file");
    assert_eq!(next_word("cat '中", "文 目录/file' more"), "文 目录/file'");
    assert_eq!(next_word("echo a\\", " b c"), " b");
    assert_eq!(next_word(r#"echo "a"#, r#" b\" c" d"#), r#" b\" c""#);
    assert_eq!(next_word(r"cat 'a", r"'\'' b'  c"), r"'\'' b'");
}

#[test]
fn only_password_options_are_treated_as_credentials() {
    for line in [
        "sudo /usr/bin/mysql -pdemo",
        "docker login -p value",
        "mongosh -p value",
        "redis-cli -a example",
        "curl -u admin:example",
        "curl --user=example",
        "git remote add demo https://test@invalid",
        "export PRIVATE_KEY=example",
    ] {
        assert!(super::sensitive(line), "{line}");
    }
    for line in [
        "ssh -p 2222 demo",
        "mkdir -p test",
        "mysql -P 3306",
        "docker run -p 8080:80",
    ] {
        assert!(!super::sensitive(line), "{line}");
    }
}

#[test]
fn command_and_option_catalog_extends_the_fragment_once() {
    let mut t = session(PS1);
    t.input("git che");
    feed(&mut t, "git che");
    assert_eq!(predict(&mut t, "git checkout"), Some("ckout"));
    assert!(key(&mut t, "f2"));
    assert_eq!(t.prediction.rows().len(), 2);
    assert_eq!(t.prediction.rows()[0].label, "历史");
    assert_eq!(t.prediction.rows()[1].command, "git cherry-pick");
    let mut options = vec![];
    super::catalog::suggest("sudo git log --graph --", &mut options);
    assert!(options
        .iter()
        .any(|item| item.command == "sudo git log --graph --oneline" && item.label == "单行摘要"));
    assert!(!options.iter().any(|item| item.command.ends_with("--graph")));
}

fn edited(prefix: &str) -> Terminal {
    let mut t = session("$ ");
    t.input(prefix);
    feed(&mut t, prefix);
    predict(&mut t, "");
    t
}

#[test]
fn lookups_are_explicit_and_have_no_shell_command_fallback() {
    for (line, expected) in [
        ("git switch fe", NameQuery::GitBranches("/a $(test)".into())),
        (
            "docker logs --follow foo",
            NameQuery::Containers { running: false },
        ),
        (
            "docker exec -it foo",
            NameQuery::Containers { running: true },
        ),
        (
            "sudo systemctl status a",
            NameQuery::Services { user: false },
        ),
        (
            "systemctl --user restart ",
            NameQuery::Services { user: true },
        ),
    ] {
        let mut t = edited(line);
        assert!(!t.prediction.querying());
        assert!(
            matches!(t.request_prediction("/a $(test)", "/home"), Some((_, Lookup::Names(q))) if q == expected)
        );
        assert!(t.request_prediction("/", "/home").is_none());
    }
    for line in [
        "git switch --",
        "echo hi",
        "systemctl status $(test)",
        "docker exec a;b",
        "git switch main | cat",
        "cat $(pwd)",
        "cd $HOME",
        "ls x && cat ./",
    ] {
        assert!(
            edited(line).request_prediction("/", "/home").is_none(),
            "{line}"
        );
    }
    assert!(edited("git checkout fe")
        .request_prediction("", "")
        .is_none());
}

#[test]
fn path_lookup_distinguishes_home_absolute_and_literal_tildes() {
    for (line, dir, fragment) in [
        ("cat ~/etc/co", "/home/test/etc", "co"),
        ("cat '~/etc/co", "/work/src/~/etc", "co"),
        ("cat /usr/bin/", "/usr/bin", ""),
        ("cd ../../../../etc/", "/etc", ""),
        (r"ls -l ../a\ b/c", "/work/a b", "c"),
        (r"cp file '中文 目录/一", "/work/src/中文 目录", "一"),
        ("sudo cat /etc/hosts", "/etc", "hosts"),
    ] {
        assert!(
            matches!(
                super::paths::lookup(line, "/work/src", "/home/test"),
                Some(Lookup::Directory { path, fragment: found }) if path == dir && found == fragment
            ),
            "{line}"
        );
    }
    for line in [
        "cd ~other/root",
        "ls -",
        "cat /etc/a*",
        "ls a\\",
        "cat abc\n",
        "echo unrelated",
    ] {
        assert!(
            super::paths::lookup(line, "/work", "/home").is_none(),
            "{line}"
        );
    }
}

#[test]
fn filenames_cannot_add_control_characters_or_change_the_shell_word() {
    let suggest = |prefix: &str, name: &str, folder: bool| {
        let result = crate::service::DirectoryMatches {
            path: "/".into(),
            fragment: if name.starts_with('.') {
                ".".into()
            } else {
                "".into()
            },
            entries: vec![(name.into(), folder)],
        };
        let mut items = vec![];
        super::paths::suggest(
            prefix,
            &super::Sources {
                history: &[],
                cwd: "/",
                home: "/",
                cached: &|_| None,
            },
            Some(&result),
            &mut items,
        );
        items.pop().map(|item| item.command)
    };
    for invalid in [
        "a\nnext",
        "a\r",
        "a\t",
        "a\x1b[31m",
        "a\u{202e}txt",
        "a/b",
        "-rf",
        ".hidden",
    ] {
        assert_eq!(suggest("cat ", invalid, false), None, "{invalid:?}");
    }
    assert_eq!(suggest("cd a", "abc", false), None);
    assert_eq!(
        suggest("cd .", ".hidden", true).as_deref(),
        Some("cd .hidden/")
    );
    assert_eq!(suggest("cat \"a", "a!b", false), None);
    for name in [
        r"a 'b' c",
        r#"a"b\"#,
        "a;echo hi",
        "a$(echo ok)",
        "a`echo hi`",
        "a[]#*?~",
        "a|b&c",
    ] {
        for prefix in ["cat a", "cat 'a", "cat \"a"] {
            let line = suggest(prefix, name, false).unwrap();
            let parsed = crate::shell_word::word(&line[4..]).unwrap();
            assert_eq!(parsed.value, name, "{line}");
            assert!(!parsed.multiple && parsed.quote.is_none(), "{line}");
        }
    }
}

#[test]
fn cancel_edit_reset_and_read_only_sessions_discard_late_results() {
    let result = || {
        Some(Suggestions::Names(
            NameQuery::GitBranches("/".into()),
            vec!["feat".into()],
        ))
    };
    for action in [
        "hide",
        "disable",
        "reset",
        "read-only",
        "edit",
        "escape",
        "f2",
        "disconnect",
    ] {
        let mut t = edited("git switch f");
        let (token, _) = t.request_prediction("/", "/").unwrap();
        match action {
            "hide" => t.prediction.hide(),
            "disable" => t.prediction.enable(false),
            "reset" => t.reset(&Prefs::default(), DARK),
            "read-only" => t.read_only = true,
            "edit" => t.input("e"),
            "disconnect" => t.online = false,
            key_name => assert!(key(&mut t, key_name)),
        }
        assert!(!t.receive_prediction(token, result()), "{action}");
        assert!(!t.prediction.querying());
        assert_eq!(predict(&mut t, ""), None);
    }
    let mut t = edited("git switch f");
    let (token, _) = t.request_prediction("/", "/").unwrap();
    assert!(!t.receive_prediction(uuid::Uuid::new_v4(), result()));
    assert!(t.prediction.querying());
    assert!(t.receive_prediction(token, result()));
    assert_eq!(predict(&mut t, ""), Some("eat"));
    assert!(!t.receive_prediction(token, None));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    t.writer = Some(tx);
    t.click_prediction(0, "git switch fake");
    t.click_prediction(1, "git switch feat");
    assert!(rx.try_recv().is_err());
    t.click_prediction(0, "git switch feat");
    t.click_prediction(0, "git switch feat");
    assert!(matches!(rx.try_recv(), Ok(Input::Bytes(b)) if b == b"eat"));
    assert!(rx.try_recv().is_err());
}
