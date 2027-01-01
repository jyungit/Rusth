//! Real PTY, render, key dispatch and settings checks. Only in a private WSL trial.
use super::*;
pub(super) const LAST: usize = 388;

pub(super) fn mouse(step: usize, w: &mut Window, c: &mut App) {
    use crate::ui::smoke::press;
    if matches!(step, 212 | 214 | 310 | 312 | 371 | 372) {
        press(w, c, "设置");
        press(w, c, "自动补全");
        press(
            w,
            c,
            if matches!(step, 212 | 310 | 371) {
                "停用"
            } else {
                "启用"
            },
        );
        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    }
    if step == 231 {
        press(w, c, "prediction-1");
    }
    if step == 241 {
        press(w, c, "置顶");
    }
    if step == 242 {
        press(w, c, "从历史中移除");
    }
    if step == 363 {
        let position = crate::ui::smoke::control("prediction-99").center();
        w.simulate_mouse_move(position, c);
        w.draw(c).clear(c);
        w.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position,
                delta: ScrollDelta::Lines(point(0., 3.)),
                ..Default::default()
            }),
            c,
        );
    }
    if step == 367 {
        crate::ui::smoke::click(w, c, 231., 394., MouseButton::Right, 1);
    }
    if step == 368 {
        press(w, c, "查询远端候选    Ctrl+空格");
    }
    match step {
        377 => press(w, c, "添加常用命令"),
        378 | 381 => press(w, c, "保存"),
        379 => crate::ui::smoke::click(w, c, 784., 140., MouseButton::Right, 1),
        380 => press(w, c, "编辑命令…"),
        _ => (),
    }
}

impl Rusth {
    pub(super) fn check_completion(
        &mut self,
        step: usize,
        run: &Trial,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> (bool, Option<&'static str>, Option<&'static str>) {
        macro_rules! wait {
            ($ok:expr) => {
                if !$ok {
                    return (false, None, None);
                }
            };
        }
        let Some(session) = self.current() else {
            return (false, None, None);
        };
        let t = &session.term;
        let screen = t.screen();
        let end = screen.trim_end();
        let prompt = t.ready() && end.ends_with('$');
        let suffix = t.prediction.suffix();
        let mut capture = None;
        let mut key = None;
        match step {
            200 => {
                wait!(prompt && session.path == run.home);
                self.toast = None;
                self.send("echo Rusth prediction ready\r");
            }
            201 => {
                wait!(prompt && screen.lines().any(|s| s == "Rusth prediction ready"));
                assert_eq!(self.commands()[0].command, "echo Rusth prediction ready");
                self.send("echo R");
            }
            202 => {
                wait!(suffix == Some("usth prediction ready"));
                assert!(end.ends_with("echo R"));
                capture = Some("completion-inline");
                key = Some("ctrl-right");
            }
            203 => {
                wait!(suffix == Some(" prediction ready"));
                assert!(end.ends_with("echo Rusth"));
                key = Some("right");
            }
            204 => {
                wait!(end.ends_with("echo Rusth prediction ready"));
                assert!(suffix.is_none() && !t.ready());
                key = Some("enter");
            }
            205 => {
                wait!(
                    prompt
                        && screen
                            .lines()
                            .filter(|s| *s == "Rusth prediction ready")
                            .count()
                            == 2
                );
                assert_eq!(self.commands()[0].count, 2);
                self.send("echo Ru");
            }
            206 => {
                wait!(suffix == Some("sth prediction ready"));
                key = Some("escape");
            }
            207 => {
                assert_eq!(suffix, None);
                self.send("s");
            }
            208 => {
                wait!(suffix == Some("th prediction ready"));
                key = Some("enter");
            }
            209 => {
                wait!(prompt && screen.lines().any(|s| s == "Rus"));
                assert_eq!(self.commands()[0].command, "echo Rus");
                self.send("echo Rz");
            }
            210 => {
                wait!(end.ends_with("echo Rz"));
                assert_eq!(suffix, None);
                key = Some("backspace");
            }
            211 => {
                wait!(suffix.is_some() && end.ends_with("echo R"));
                self.send("ust");
            }
            212 => {
                wait!(suffix == Some("h prediction ready"));
            }
            213 => {
                wait!(!self.prefs.autocomplete && suffix.is_none());
                assert!(!Prefs::load(&run.root).unwrap().autocomplete);
                key = Some("right");
            }
            214 => {
                assert!(end.ends_with("echo Rust") && suffix.is_none());
            }
            215 => {
                wait!(self.prefs.autocomplete);
                key = Some("ctrl-c");
            }
            216 => {
                wait!(prompt);
                self.send("echo Ru");
            }
            217 => {
                wait!(suffix.is_some());
                key = Some("left");
            }
            218 => {
                assert!(suffix.is_none());
                key = Some("right");
            }
            219 => {
                assert!(end.ends_with("echo Ru"));
                key = Some("ctrl-c");
            }
            220 => {
                wait!(prompt);
                self.send("printf 'Password: '; read -rs value; echo\r");
            }
            221 => {
                wait!(end.ends_with("Password:"));
                self.send("echo Ru");
            }
            222 => {
                assert_eq!(suffix, None);
                assert!(end.ends_with("Password:"));
                key = Some("enter");
            }
            223 => {
                wait!(prompt);
                assert!(!self.commands().iter().any(|e| e.command == "echo Ru"));
                self.send("echo R");
            }
            224 => {
                wait!(suffix.is_some());
                key = Some("f2");
            }
            225 => {
                wait!(t.prediction.rows().len() == 2);
                assert_eq!(suffix, Some("usth prediction ready"));
                key = Some("down");
            }
            226 => {
                assert_eq!(suffix, Some("us"));
                capture = Some("completion-list");
                key = Some("up");
            }
            227 => {
                assert_eq!(t.prediction.selected, 0);
                key = Some("right");
            }
            228 => {
                wait!(end.ends_with("echo Rusth prediction ready") && suffix.is_none());
                key = Some("ctrl-c");
            }
            229 => {
                wait!(prompt);
                self.send("echo R");
            }
            230 => {
                wait!(t.prediction.rows().len() == 2);
                key = Some("up");
            }
            231 => {
                assert_eq!(t.prediction.selected, 1);
            }
            232 => {
                wait!(end.ends_with("echo Rus"));
                assert!(!t.ready());
                key = Some("f2");
            }
            233 => {
                assert!(!t.prediction.list);
                key = Some("ctrl-c");
            }
            234 => {
                wait!(prompt);
                self.send("cd dem");
            }
            235 => {
                wait!(end.ends_with("cd dem"));
                key = Some("tab");
            }
            236 => {
                wait!(end.ends_with("cd demo/"));
                key = Some("ctrl-c");
            }
            237 => {
                wait!(prompt);
                // A second saved profile, even on the same test sshd, must
                // not inherit the first one's commands, pins or suggestions.
                self.show(Modal::Form(None), w, c);
                self.key = true;
                for (i, v) in [
                    "WSL Other",
                    "127.0.0.1",
                    &run.port.to_string(),
                    &run.user,
                    "",
                    &run.key,
                ]
                .iter()
                .enumerate()
                {
                    self.fields[i].update(c, |f, c| f.set(v, c));
                }
                self.save = false;
                self.confirm(true, w, c);
            }
            238 => {
                wait!(self.sessions.len() == 2 && prompt && session.path == run.home);
                assert!(self.commands().is_empty());
                assert_ne!(self.sessions[0].command_scope, session.command_scope);
                self.send("echo Ru");
            }
            239 => {
                wait!(end.ends_with("echo Ru"));
                assert!(suffix.is_none());
                self.send("sth prediction ready\r");
            }
            240 => {
                wait!(prompt && self.commands().len() == 1);
                assert_eq!(self.commands()[0].count, 1);
                self.prefs.sidebar_view = SidebarView::Commands;
            }
            241 | 242 => {
                assert_eq!(self.commands()[0].favorite, step == 242);
                self.popup = Some((
                    Popup::Command(self.commands()[0].command.clone()),
                    MenuAnchor::Pointer(point(px(620.), px(130.))),
                ));
            }
            243 => {
                assert!(self.commands().is_empty());
                self.prefs.sidebar_view = SidebarView::Files;
                self.select(self.sessions[0].id, w, c);
            }
            244 => {
                wait!(prompt);
                assert!(self
                    .commands()
                    .iter()
                    .any(|e| e.command == "echo Rusth prediction ready"
                        && e.count == 2
                        && !e.favorite));
                self.send("echo Rust");
            }
            245 => {
                wait!(suffix == Some("h prediction ready"));
                self.select(self.sessions[1].id, w, c);
            }
            246 => {
                assert!(self.commands().is_empty() && suffix.is_none());
                self.select(self.sessions[0].id, w, c);
            }
            247 => {
                wait!(suffix == Some("h prediction ready"));
                key = Some("ctrl-c");
            }
            248 => {
                wait!(prompt);
                self.send("cd de");
            }
            249 => {
                wait!(suffix == Some("mo/"));
                key = Some("right");
            }
            250 => {
                wait!(end.ends_with("cd demo/"));
                key = Some("enter");
            }
            251 => {
                wait!(prompt && session.path == format!("{}/demo", run.home));
                self.send("cat 欢");
            }
            252 => {
                wait!(suffix == Some("迎.txt"));
                key = Some("right");
            }
            253 => {
                wait!(end.ends_with("cat 欢迎.txt"));
                key = Some("enter");
            }
            254 => {
                wait!(prompt && screen.contains("OpenSSH on Ubuntu WSL 2"));
                self.send("cd 中");
            }
            255 => {
                wait!(suffix == Some("文\\ 目录/"));
                let image = w.render_to_image().unwrap();
                let scale = image.width() as f32 / f32::from(w.viewport_size().width);
                let pixel = |v: Pixels| (f32::from(v) * scale).round() as u32;
                let x = pixel(t.caret.left() + px(1.5 * t.cw));
                let y = pixel(t.caret.top() + px(1.));
                assert_eq!(
                    image.get_pixel(x, y).0[..3],
                    self.p.accent.to_be_bytes()[1..],
                    "the block cursor must cover both cells of a CJK prediction"
                );
                capture = Some("completion-path");
                key = Some("ctrl-right");
            }
            256 => {
                wait!(end.ends_with("cd 中文\\ 目录/"));
                key = Some("enter");
            }
            257 => {
                wait!(prompt && session.path == format!("{}/demo/中文 目录", run.home));
                self.send("cat ../hel");
            }
            258 => {
                wait!(suffix == Some("lo.py"));
                key = Some("ctrl-c");
            }
            259 => {
                wait!(prompt);
                self.send("cd '../中");
            }
            260 => {
                wait!(suffix == Some("文 目录/'"));
                key = Some("ctrl-right");
            }
            261 => {
                wait!(end.ends_with("cd '../中文 目录/'"));
                key = Some("enter");
            }
            262 => {
                wait!(prompt && session.pending_cwd.is_none());
                self.send("pwd\r");
            }
            263 => {
                wait!(
                    prompt
                        && screen
                            .lines()
                            .any(|s| s == format!("{}/demo/中文 目录", run.home))
                );
            }
            264 => {
                wait!(prompt);
                self.send("git che");
            }
            265 => {
                wait!(suffix == Some("ckout"));
                key = Some("right");
            }
            266 => {
                wait!(end.ends_with("git checkout"));
                key = Some("ctrl-c");
            }
            267 => {
                wait!(prompt);
                self.send("docker co");
            }
            268 => {
                wait!(suffix == Some("mpose"));
                key = Some("right");
            }
            269 => {
                wait!(end.ends_with("docker compose"));
                self.send(" up --d");
            }
            270 => {
                wait!(suffix == Some("etach"));
                key = Some("right");
            }
            271 => {
                wait!(end.ends_with("docker compose up --detach"));
                key = Some("ctrl-c");
            }
            272 => {
                wait!(prompt);
                self.send("sudo systemctl re");
            }
            273 => {
                wait!(suffix == Some("start"));
                key = Some("f2");
            }
            274 => {
                wait!(t.prediction.rows().len() == 2);
                assert_eq!(t.prediction.rows()[1].label, "重载配置");
                capture = Some("completion-options");
                key = Some("down");
            }
            275 => {
                assert_eq!(suffix, Some("load"));
                key = Some("ctrl-c");
            }
            276 => {
                wait!(prompt);
                assert!(!self
                    .commands()
                    .iter()
                    .any(|e| e.command.contains("docker") || e.command.contains("systemctl")));
                key = Some("f2");
            }
            277 => {
                wait!(prompt);
                self.send("cd /usr/lo");
            }
            278 => {
                wait!(end.ends_with("cd /usr/lo"));
                assert!(suffix.is_none());
                key = Some("ctrl-space");
            }
            279 => {
                wait!(suffix == Some("cal/"));
                assert!(session.path.ends_with("中文 目录"));
                assert_eq!(t.prediction.rows()[0].label, "目录");
                key = Some("ctrl-c");
            }
            280 => {
                wait!(prompt);
                self.send("git init -q -b main && git -c user.name=Local -c user.email=test@example.org commit -qm init --allow-empty && git branch rusth-live && echo GIT-$((2+3))\r");
            }
            281 => {
                wait!(prompt && screen.lines().any(|s| s == "GIT-5"));
                self.send("git switch ru");
            }
            282 => {
                wait!(end.ends_with("git switch ru"));
                assert!(suffix.is_none());
                key = Some("ctrl-space");
            }
            283 => {
                wait!(suffix == Some("sth-live"));
                assert_eq!(t.prediction.rows()[0].label, "分支");
                key = Some("right");
            }
            284 => {
                wait!(end.ends_with("git switch rusth-live"));
                key = Some("ctrl-c");
            }
            285 => {
                wait!(prompt);
                self.send("git checkout rusth-");
            }
            286 => {
                wait!(suffix == Some("live"));
                assert!(t.prediction.rows().is_empty());
                key = Some("ctrl-c");
            }
            287 => {
                wait!(prompt);
                self.send("systemctl status apt-daily.");
            }
            288 => {
                wait!(end.ends_with("systemctl status apt-daily."));
                key = Some("ctrl-space");
            }
            289 => {
                wait!(suffix == Some("service"));
                assert_eq!(t.prediction.rows()[0].label, "服务");
                key = Some("ctrl-c");
            }
            290 => {
                wait!(prompt);
                self.send("docker logs ");
            }
            291 => {
                wait!(end.ends_with("docker logs"));
                key = Some("ctrl-space");
            }
            292 => {
                wait!(t.prediction.rows().len() == 2 && suffix == Some("rusth-app"));
                assert!(t.prediction.rows().iter().all(|i| i.label == "容器"));
                key = Some("down");
            }
            293 => {
                assert_eq!(suffix, Some("rusth-worker"));
                capture = Some("completion-remote");
                key = Some("right");
            }
            294 => {
                wait!(end.ends_with("docker logs rusth-worker"));
                key = Some("ctrl-c");
            }
            295 => {
                wait!(prompt);
                self.send("docker exec -it ");
            }
            296 => {
                wait!(end.ends_with("docker exec -it"));
                key = Some("ctrl-space");
            }
            297 => {
                wait!(t.prediction.querying());
                key = Some("escape");
            }
            298 => {
                assert!(!t.prediction.querying() && suffix.is_none());
                key = Some("ctrl-c");
            }
            299 => {
                wait!(prompt);
                self.send("sleep 1.2; echo DONE-$((3+3))\r");
            }
            300 => {
                wait!(prompt && screen.lines().any(|s| s == "DONE-6"));
                assert_eq!(suffix, None);
                self.send("docker exec -it rusth-");
            }
            301 => {
                wait!(end.ends_with("docker exec -it rusth-"));
                assert!(suffix.is_none());
                key = Some("ctrl-space");
            }
            302 => {
                wait!(suffix == Some("app"));
                assert_eq!(t.prediction.rows().len(), 1);
                key = Some("right");
            }
            303 => {
                wait!(end.ends_with("docker exec -it rusth-app"));
                key = Some("ctrl-c");
            }
            304 => {
                wait!(prompt);
                assert!(!self
                    .commands()
                    .iter()
                    .any(|e| e.command.contains("docker") || e.command.contains("systemctl")));
            }
            305 => {
                wait!(prompt);
                self.send("docker exec -it r");
            }
            306 | 309 => {
                wait!(end.ends_with("docker exec -it r"));
                key = Some("ctrl-space");
            }
            307 => {
                wait!(t.prediction.querying());
                self.select(self.sessions[1].id, w, c);
            }
            308 => {
                assert!(suffix.is_none() && !self.sessions[0].term.prediction.querying());
                self.select(self.sessions[0].id, w, c);
            }
            310 => {
                wait!(t.prediction.querying());
            }
            311 => {
                assert!(!self.prefs.autocomplete && !t.prediction.querying() && suffix.is_none());
                key = Some("ctrl-c");
            }
            312 => {
                wait!(prompt);
            }
            313 => {
                wait!(self.prefs.autocomplete);
                w.resize(size(px(960.), px(640.)));
            }
            314 => {
                wait!(t.size().0 <= 65 && prompt);
                self.send("seq 1 50\r");
            }
            315 => {
                wait!(prompt && screen.lines().any(|s| s == "50"));
                self.send("git ");
            }
            316 => {
                wait!(suffix.is_some());
                key = Some("f2");
            }
            317 => {
                wait!(t.prediction.visible_rows().len() == 7);
                assert!(t.prediction.rows().len() > 7);
                let first = crate::ui::smoke::control("prediction-0");
                let last = crate::ui::smoke::control("prediction-6");
                assert!(first.top() >= t.rect.top() && last.bottom() < t.caret.top());
                assert!(first.left() >= t.rect.left() && first.right() <= t.rect.right());
                capture = Some("completion-bottom");
                key = Some("f2");
            }
            318 => {
                assert!(t.prediction.rows().is_empty());
                key = Some("ctrl-c");
            }
            319 => {
                wait!(prompt);
                self.send(&format!("echo {} safe-wrap\r", "abcdefgh".repeat(10)));
            }
            320 => {
                wait!(prompt && end.replace('\n', "").contains("safe-wrap"));
                assert_eq!(
                    self.commands()[0].command,
                    format!("echo {} safe-wrap", "abcdefgh".repeat(10))
                );
                self.send(&format!("echo {}", "abcdefgh".repeat(9)));
            }
            321 => {
                wait!(suffix == Some("abcdefgh safe-wrap"));
                capture = Some("completion-wrapped");
                key = Some("right");
            }
            322 => {
                wait!(end
                    .replace('\n', "")
                    .ends_with(&format!("echo {} safe-wrap", "abcdefgh".repeat(10))));
                key = Some("enter");
            }
            323 => {
                wait!(prompt);
                assert_eq!(self.commands()[0].count, 2);
                assert_eq!(
                    self.commands()[0].command,
                    format!("echo {} safe-wrap", "abcdefgh".repeat(10))
                );
                self.send("git che");
            }
            324 => {
                wait!(suffix == Some("ckout"));
                self.replace_and_mark_text_in_range(None, "输入", None, w, c);
            }
            325 => {
                wait!(suffix.is_none() && t.composition == "输入");
                self.unmark_text(w, c);
            }
            326 => {
                wait!(suffix == Some("ckout"));
                key = Some("ctrl-c");
            }
            327 => {
                wait!(prompt);
                self.send("git ");
            }
            328 => {
                wait!(suffix.is_some());
                key = Some("f2");
            }
            329 => {
                wait!(!t.prediction.rows().is_empty());
                key = Some("up");
            }
            330 => {
                let last = t.prediction.rows().len() - 1;
                assert_eq!(t.prediction.selected, last);
                assert!(t.prediction.visible_rows().contains(&last));
                assert_eq!(t.prediction.rows()[last].command, "git cherry-pick");
                key = Some("right");
            }
            331 => {
                wait!(end.ends_with("git cherry-pick"));
                key = Some("ctrl-c");
            }
            332 => {
                wait!(prompt);
                self.send("git switch nonexistent");
            }
            333 => {
                wait!(end.ends_with("git switch nonexistent"));
                key = Some("ctrl-space");
            }
            334 => {
                wait!(!t.prediction.querying() && t.prediction.panel_open());
                assert!(t.prediction.rows().is_empty());
                key = Some("escape");
            }
            335 => {
                assert!(!t.prediction.panel_open());
                key = Some("ctrl-c");
            }
            336 => {
                wait!(prompt);
                self.send("echo multi word first\r");
            }
            337 => {
                wait!(prompt && self.commands()[0].command == "echo multi word first");
                self.send("echo multi word second\r");
            }
            338 => {
                wait!(prompt && self.commands()[0].command == "echo multi word second");
                self.replace_text_in_range(None, "echo mu", w, c);
            }
            339 => {
                wait!(t.prediction.rows().len() == 2 && suffix == Some("lti word second"));
                key = Some("down");
            }
            340 => {
                assert_eq!(suffix, Some("lti word first"));
                key = Some("ctrl-right");
            }
            341 => {
                wait!(suffix == Some(" word first"));
                key = Some("ctrl-right");
            }
            342 => {
                wait!(suffix == Some(" first"));
                key = Some("right");
            }
            343 => {
                wait!(end.ends_with("echo multi word first"));
                key = Some("ctrl-c");
            }
            344 => {
                wait!(prompt);
                self.send("cat /not-a-real-rusth-folder/file");
            }
            345 => {
                wait!(end
                    .replace('\n', "")
                    .ends_with("/not-a-real-rusth-folder/file"));
                key = Some("ctrl-space");
            }
            346 => {
                wait!(
                    !t.prediction.querying()
                        && self
                            .toast
                            .as_ref()
                            .is_some_and(|(msg, _, _)| msg.contains("无法获取远端候选"))
                );
                assert!(session.path.ends_with("中文 目录") && t.online);
                key = Some("ctrl-c");
            }
            347 => {
                wait!(prompt);
                self.send("cd ~/lookup/to-d");
            }
            348 => {
                wait!(end.ends_with("cd ~/lookup/to-d"));
                key = Some("ctrl-space");
            }
            349 => {
                wait!(suffix == Some("emo/"));
                assert_eq!(t.prediction.rows()[0].label, "目录");
                assert!(session
                    .directories
                    .get(&format!("{}/lookup", run.home))
                    .is_none());
                key = Some("ctrl-c");
            }
            350 => {
                wait!(prompt);
                self.send("cat ~/lookup/'mi");
            }
            351 => {
                wait!(end.ends_with("cat ~/lookup/'mi"));
                key = Some("ctrl-space");
            }
            352 => {
                wait!(suffix == Some(r"x'\''$(echo ok).txt'"));
                assert_eq!(t.prediction.rows().len(), 1);
                key = Some("ctrl-right");
            }
            353 => {
                wait!(end
                    .replace('\n', "")
                    .ends_with(r"cat ~/lookup/'mix'\''$(echo ok).txt'"));
                key = Some("enter");
            }
            354 => {
                wait!(prompt && screen.lines().any(|s| s == "literal-path-ok"));
                self.send("cat ~/lookup/mi");
            }
            355 => {
                wait!(suffix == Some(r"x\'\$\(echo\ ok\).txt"));
                key = Some("right");
            }
            356 => {
                wait!(end
                    .replace('\n', "")
                    .ends_with(r"cat ~/lookup/mix\'\$\(echo\ ok\).txt"));
                key = Some("enter");
            }
            357 => {
                wait!(prompt && screen.lines().filter(|s| *s == "literal-path-ok").count() == 2);
                self.send("cat ~/lookup/.ru");
            }
            358 => {
                wait!(end.ends_with("cat ~/lookup/.ru"));
                key = Some("ctrl-space");
            }
            359 => {
                wait!(suffix == Some("sth-test"));
                key = Some("ctrl-c");
            }
            360 => {
                wait!(prompt);
                self.send("cat ~/lookup/link-");
            }
            361 => {
                wait!(end.ends_with("cat ~/lookup/link-"));
                key = Some("ctrl-space");
            }
            362 => {
                wait!(t.prediction.rows().len() == 100);
                assert!(session.path.ends_with("中文 目录"));
                key = Some("up");
            }
            363 => {
                assert_eq!(t.prediction.selected, 99);
                assert!(t.prediction.visible_rows().contains(&99));
            }
            364 => {
                assert_eq!(t.prediction.selected, 96);
                assert!(!t.scrolled());
                key = Some("escape");
            }
            365 => {
                assert!(!t.prediction.panel_open());
                key = Some("ctrl-c");
            }
            366 => {
                wait!(prompt);
                self.send("git switch rusth-l");
            }
            367 => {
                wait!(end.ends_with("git switch rusth-l"));
            }
            368 => {
                wait!(matches!(self.popup, Some((Popup::Terminal, _))));
                capture = Some("completion-menu");
            }
            369 => {
                wait!(suffix == Some("ive") && t.prediction.rows().len() == 1);
                key = Some("ctrl-c");
            }
            370 => {
                wait!(prompt);
                self.send("echo Rust");
            }
            371 => {
                wait!(suffix == Some("h prediction ready"));
            }
            372 => {
                assert!(!self.prefs.autocomplete && suffix.is_none());
            }
            373 => {
                wait!(self.prefs.autocomplete && suffix == Some("h prediction ready"));
                key = Some("right");
            }
            374 => {
                wait!(end.ends_with("echo Rusth prediction ready"));
                key = Some("ctrl-c");
            }
            375 => {
                wait!(prompt);
                key = Some("f2");
            }
            376 => {
                wait!(prompt);
                assert!(t.prediction.list);
                self.select(self.sessions[1].id, w, c);
                self.prefs.sidebar_view = SidebarView::Commands;
            }
            377 => {
                assert!(self.commands().is_empty());
            }
            378 => {
                assert!(matches!(self.modal, Some(Modal::Snippet(_, None))));
                self.fields[0].update(c, |f, c| f.set("echo scoped original", c));
            }
            379 => {
                assert_eq!(self.commands().len(), 1);
                assert_eq!(self.commands()[0].command, "echo scoped original");
                assert!(self.commands()[0].favorite);
            }
            380 => {
                assert!(
                    matches!(&self.popup, Some((Popup::Command(cmd), _)) if cmd == "echo scoped original")
                );
            }
            381 => {
                assert_eq!(self.text(0, c), "echo scoped original");
                self.fields[0].update(c, |f, c| f.set("echo scoped edited", c));
            }
            382 => {
                assert_eq!(self.commands().len(), 1);
                assert_eq!(self.commands()[0].command, "echo scoped edited");
                assert!(self.commands()[0].favorite);
                self.start(session.c.clone(), None, None, None, w, c);
            }
            383 => {
                wait!(self.sessions.len() == 3 && prompt && session.path == run.home);
                assert_eq!(session.command_scope, self.sessions[1].command_scope);
                assert_eq!(self.commands().len(), 1);
                self.send("echo sco");
            }
            384 => {
                wait!(suffix == Some("ped edited"));
                key = Some("ctrl-c");
            }
            385 => {
                wait!(prompt);
                self.show(
                    Modal::Snippet(self.active, Some("echo scoped edited".into())),
                    w,
                    c,
                );
                self.fields[0].update(c, |f, c| f.set("echo wrong profile", c));
                self.select(self.sessions[0].id, w, c);
            }
            386 => {
                self.confirm(false, w, c);
                assert!(!self.form_error.is_empty());
                self.cancel_modal(w, c);
                assert!(!self
                    .commands()
                    .iter()
                    .any(|e| e.command.contains("scoped") || e.command.contains("wrong profile")));
                self.send("echo sco");
            }
            387 => {
                wait!(end.ends_with("echo sco"));
                assert!(suffix.is_none());
                key = Some("ctrl-c");
            }
            388 => {
                wait!(prompt);
                let p = Prefs::load(&run.root).unwrap();
                let saved = p.history(self.sessions[1].command_scope.as_ref().unwrap());
                assert_eq!(saved.len(), 1);
                assert!(saved[0].favorite && saved[0].command == "echo scoped edited");
            }
            _ => unreachable!(),
        }
        (true, capture, key)
    }
}
