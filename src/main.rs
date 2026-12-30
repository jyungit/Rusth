#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod agent;
mod agent_ipc;
mod consent;
mod icons;
mod input;
mod instance;
mod local_edits;
mod prefs;
mod service;
mod shell_word;
mod terminal;
mod ui;
mod update;
mod virtual_drag;
use gpui::{prelude::*, *};
use service::AppState;
use std::{path::PathBuf, sync::Arc};
fn string_error(e: rusth_core::CoreError) -> String {
    e.to_string()
}
fn main() {
    if let Err(e) = run() {
        eprintln!("Rusth: {e:#}");
        let _ = rfd::MessageDialog::new()
            .set_title("Rusth · 启动失败")
            .set_description(format!("{e:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
fn run() -> anyhow::Result<()> {
    let testing = std::env::var_os("RUSTH_PROFILE").map(PathBuf::from);
    let dir = testing.clone().unwrap_or_else(|| {
        rusth_core::Vault::default_path()
            .parent()
            .unwrap()
            .to_owned()
    });
    let Some((_lock, property)) = instance::acquire(&dir)? else {
        return Ok(());
    };
    let edits = testing
        .clone()
        .unwrap_or_else(|| {
            dirs::data_local_dir()
                .unwrap_or_else(|| dir.clone())
                .join("com.rusth.desktop")
        })
        .join("local-edits");
    let rt = tokio::runtime::Runtime::new()?;
    let service = Arc::new(rt.block_on(AppState::open(dir, edits))?);
    let state = service.clone();
    let connections = state.vault.blocking_lock().list();
    let settings = prefs::Prefs::load(&state.dir)?;
    if testing.is_none() {
        rt.spawn_blocking(virtual_drag::cleanup_stale);
    }
    gpui_platform::application().run(move |cx| {
        input::bind(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1440.), px(920.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Rusth".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(960.), px(640.))),
                ..Default::default()
            },
            move |w, cx| {
                instance::register(w, &property);
                cx.new(|cx| ui::Rusth::new(w, cx, state, connections, settings))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    rt.block_on(service.sessions.disconnect_all());
    Ok(())
}
