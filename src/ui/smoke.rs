//! Optional Windows integration test. Always run with an empty, isolated profile.
use super::*;
impl Rusth {
    pub(super) fn smoke(w: &Window, cx: &mut Context<Self>) {
        let Some(port) = std::env::var("RUSTH_SMOKE_PORT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
        else {
            return;
        };
        let path =
            PathBuf::from(std::env::var_os("RUSTH_PROFILE").expect("isolated profile required"));
        assert!(!path.join("connections.json").exists());
        cx.spawn_in(w, async move |weak, cx| {
            for step in 0..=41 {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                cx.update(|w, c| {
                    w.draw(c).clear(c);
                    let capture = match step {
                        0 => Some("vault"), 2 => Some("form"), 4 => Some("host"), 11 => Some("session"),
                        12 => Some("settings"), 14 => Some("library"), 17 => Some("properties"),
                        20 => Some("compact"), 22 => Some("commands"), 26 => Some("undo"), 31 => Some("rename"), 39 => Some("tabs"), 40 => Some("long-error"), _ => None,
                    };
                    if let Some(name) = capture {
                        w.render_to_image().unwrap().save(path.join(format!("{name}.png"))).unwrap();
                    }
                    eprintln!("step {step}");
                    if step == 30 {w.dispatch_keystroke(Keystroke::parse("f2").unwrap(),c); return;}
                    if step == 1 { w.dispatch_keystroke(Keystroke::parse("ctrl-n").unwrap(), c); return; }
                    if (6..=9).contains(&step) {
                        let command = ["pwd", "ls", "whoami", "date"][step-6];
                        for i in 0..command.len() { w.dispatch_keystroke(Keystroke::parse(&command[i..i+1]).unwrap(), c); }
                        w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), c);
                        return;
                    }
                    weak.update(c, |a, c| {
                        match step {
                            0 => a.prefs.theme = 1,
                            2 => {
                                assert!(matches!(a.modal, Some(Modal::Form(None))));
                                for (i, s) in ["Rusth 本地联调", "127.0.0.1", &port.to_string(), "tester", "test-password"].iter().enumerate() {
                                    a.fields[i].update(c, |f, c| f.set(s, c));
                                }
                                a.save = false;
                                a.confirm(true, w, c);
                            }
                            4 => {
                                assert!(matches!(&a.modal, Some(Modal::Host(_,h,false)) if h.host=="127.0.0.1" && h.port==port));
                                a.confirm(false,w,c);
                            }
                            10 => {
                                let t = a.current().unwrap();
                                assert!(t.term.online && t.files.iter().any(|e|e.name=="welcome.txt"));
                                assert_eq!(t.term.markers.len(), 4);
                                assert_eq!(a.prefs.history.iter().map(|v|v.command.as_str()).collect::<Vec<_>>(), ["date", "whoami", "ls", "pwd"]);
                                assert!(t.term.selection().is_none());
                                a.toast = None;
                                a.terminal().unwrap().hover = Some(2);
                            }
                            11 => {
                                a.terminal().unwrap().hover = None;
                                a.prefs.theme = 2;
                                a.popup = Some((Popup::Settings, point(px(700.),px(44.))));
                            }
                            13 => {a.select(0,w,c); a.prefs.theme = 1;}
                            15 => {let id = a.sessions[0].id; a.select(id,w,c);}
                            16 => {
                                let entry = a.current().unwrap().files.iter().find(|e|e.name=="welcome.txt").unwrap().clone();
                                a.inspect(a.active, entry, false);
                            }
                            17 => {
                                assert!(matches!(a.modal, Some(Modal::Properties(..))));
                                a.dismiss(w,c);
                                w.resize(size(px(960.),px(640.)));
                            }
                            20 => {assert_eq!(a.current().unwrap().term.markers.len(), 4); a.prefs.commands=true;}
                            22 => {
                                a.prefs.commands=false;
                                let entry = a.current().unwrap().files.iter().find(|e|e.name=="welcome.txt").unwrap().clone();
                                a.inspect(a.active, entry, true);
                            }
                            24 => {
                                assert!(matches!(a.modal, Some(Modal::Confirm(_, Job::Delete(..), _))));
                                a.confirm(false, w, c);
                            }
                            26 => {
                                let t = a.tab(a.active).unwrap();
                                assert!(t.locked("/welcome.txt"));
                                t.pending = None;
                                a.refresh_files(a.active);
                            }
                            28 => {
                                assert!(a.current().unwrap().files.iter().any(|e|e.name=="welcome.txt"));
                                assert!(!a.current().unwrap().files.iter().any(|e| e.name=="rusth-smoke" || e.name=="rusth-renamed"));
                                a.show(Modal::Name(a.active,None),w,c);
                                a.fields[0].update(c, |f,c| f.set("rusth-smoke",c));
                                a.confirm(false,w,c);
                            }
                            29 => {
                                let t = a.tab(a.active).unwrap();
                                t.selected = Some(t.files.iter().position(|e|e.name=="rusth-smoke").unwrap());
                                w.focus(&a.file_focus,c);
                            }
                            31 => {
                                assert!(matches!(a.modal,Some(Modal::Name(_,Some(_)))));
                                a.fields[0].update(c, |f,c|f.set("rusth-renamed",c));
                                a.confirm(false,w,c);
                            }
                            33 => {
                                let t = a.current().unwrap();
                                assert!(t.files.iter().any(|e|e.name=="rusth-renamed"));
                                a.job(a.active,Job::Delete("/rusth-renamed".into(),1));
                            }
                            35 => {
                                let t = a.current().unwrap();
                                assert!(!t.files.iter().any(|e|e.name=="rusth-renamed"));
                                a.start(t.c.clone(),Some("test-password".into()),None,None,w,c);
                            }
                            38 => {
                                assert_eq!(a.sessions.len(),2);
                                assert!(a.sessions.iter().all(|t|t.term.online && t.files.iter().any(|e|e.name=="welcome.txt")));
                                assert!(a.current().unwrap().term.markers.is_empty());
                                a.select(a.sessions[0].id,w,c);
                                assert_eq!(a.current().unwrap().term.markers.len(),4);
                                a.toast=None;
                            }
                            39 => {
                                a.error(format!("传输未完成\n{}", (1..=15).map(|i| format!("文档 {i}.txt · 目标文件已存在")).collect::<Vec<_>>().join("\n")));
                                a.note("后台操作完成");
                                assert!(matches!(&a.toast, Some((msg, _, true)) if msg.contains("文档 15.txt")));
                            }
                            41 => {
                                a.sessions.clear(); w.remove_window(); c.quit();
                            }
                            _ => (),
                        }
                        c.notify();
                    }).unwrap();
                    if matches!(step, 11 | 39) { w.draw(c).clear(c); }
                }).unwrap();
            }
        }).detach();
    }
}
