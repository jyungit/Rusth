//! The selected device, last good readings and pause state belong to the tab.
use super::controls::*;
use super::*;
use rusth_core::performance::{Cpu, Disk, Gpu, Memory, ProbeError, Snapshot};

#[derive(Default)]
pub(super) struct State {
    pub(super) paused: bool,
    pub(super) updated: Option<chrono::DateTime<chrono::Local>>,
    pub(super) error: Option<ProbeError>,
    pub(super) selected: usize,
    cards: Vec<Card>,
    os: SharedString,
    scroll: ScrollHandle,
}

impl State {
    pub(super) fn update(&mut self, data: Snapshot) {
        let mut cards = vec![Card::cpu(data.cpu), Card::memory(data.memory)];
        for (index, gpu) in data.gpus.into_iter().enumerate() {
            cards.push(Card::gpu(index, gpu));
        }
        let mut ssds = 0;
        let mut others = 0;
        let single = data.disks.len() == 1;
        for disk in data.disks {
            let number = if disk.ssd { &mut ssds } else { &mut others };
            let name = match (disk.ssd, single) {
                (true, _) => format!("SSD {number}"),
                (false, true) => "磁盘".into(),
                _ => format!("磁盘 {number}"),
            };
            *number += 1;
            cards.push(Card::disk(name, disk));
        }
        self.selected = self
            .cards
            .get(self.selected)
            .and_then(|old| cards.iter().position(|new| old.device == new.device))
            .unwrap_or_default();
        self.cards = cards;
        self.os = if data.os.is_empty() {
            "Linux".into()
        } else {
            data.os.into()
        };
        self.updated = Some(chrono::Local::now());
        self.error = None;
    }
    fn pick(&mut self, index: usize) {
        if index < self.cards.len() {
            self.selected = index;
            self.scroll.scroll_to_item(1);
        }
    }
}

impl Rusth {
    pub(super) fn poll_performance(&mut self, manual: bool) {
        if !self.prefs.sidebar
            || self.prefs.sidebar_view != SidebarView::Performance
            || !self.window_visible
        {
            self.monitor = None;
            return;
        }
        let id = self.active;
        if self
            .monitor
            .as_ref()
            .is_some_and(|monitor| monitor.id != id)
        {
            self.monitor = None;
        }
        let Some(t) = self
            .current()
            .filter(|t| t.term.online && t.agent.is_none())
        else {
            self.monitor = None;
            return;
        };
        if t.performance.paused && !manual {
            return;
        }
        let error = t.performance.error;
        self.monitor
            .get_or_insert_with(|| self.state.monitor(id, self.tx.clone()))
            .request(manual, error);
    }

    pub(super) fn receive_performance(
        &mut self,
        id: Id,
        token: uuid::Uuid,
        result: crate::service::Sample,
    ) {
        // A reply already in the UI queue may predate a pause, tab switch or reconnect.
        let Some(monitor) = self
            .monitor
            .as_mut()
            .filter(|m| m.token == token && m.id == id)
        else {
            return;
        };
        monitor.busy = false;
        if let Some(t) = self.tab(id) {
            match result {
                Ok(data) => t.performance.update(*data),
                Err(error) => t.performance.error = Some(error),
            }
            if t.performance.paused {
                self.monitor = None;
            }
        }
    }

    pub(super) fn toggle_sampling(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tab(self.active) {
            t.performance.paused = !t.performance.paused;
            self.monitor = None;
            self.poll_performance(false);
            w.focus(&self.file_focus, cx);
        }
    }

    pub(super) fn performance_key(
        &mut self,
        key: &str,
        modifiers: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if modifiers.modified() {
            return;
        }
        match key {
            "escape" => w.focus(&self.focus, cx),
            "f5" => self.poll_performance(true),
            "space" => self.toggle_sampling(w, cx),
            "left" | "right" | "up" | "down" => {
                let Some(t) = self.tab(self.active) else {
                    return;
                };
                let state = &mut t.performance;
                let delta = match key {
                    "left" => -1,
                    "right" => 1,
                    "up" => -2,
                    _ => 2,
                };
                state.pick(
                    state
                        .selected
                        .saturating_add_signed(delta)
                        .min(state.cards.len().saturating_sub(1)),
                );
            }
            _ => {}
        }
    }
}

const UNKNOWN: &str = "不可用";

#[derive(PartialEq)]
enum Device {
    Cpu,
    Memory,
    Gpu(String),
    Disk(String),
}

struct Card {
    device: Device,
    name: SharedString,
    model: SharedString,
    usage: Option<f32>,
    hint: SharedString,
    temperature: Option<SharedString>,
    facts: Vec<(&'static str, String)>,
    health: Option<bool>,
}

fn percent(value: Option<f32>) -> String {
    match value {
        Some(v) if v > 0. && v < 1. => "<1%".into(),
        Some(v) => format!("{v:.0}%"),
        None => "—".into(),
    }
}

fn ratio(used: Option<u64>, total: Option<u64>) -> Option<f32> {
    let (used, total) = (used?, total?);
    (total > 0 && used <= total).then(|| used as f32 / total as f32 * 100.)
}

fn temperature(value: Option<f32>) -> String {
    value.map_or_else(|| UNKNOWN.into(), |v| format!("{v:.0} °C"))
}

fn rate(value: Option<u64>) -> String {
    value.map_or_else(|| UNKNOWN.into(), |v| format!("{}/s", format_size(v)))
}

fn size_pair(used: Option<u64>, total: Option<u64>) -> String {
    let Some(total) = total else {
        return UNKNOWN.into();
    };
    let capacity = format_size(total).replace(".0 ", " ");
    let Some(used) = used.filter(|&n| n <= total) else {
        return format!("— / {capacity}");
    };
    let amount = format_size(used).replace(".0 ", " ");
    let mut first = amount.as_str();
    if let Some((_, unit)) = capacity.split_once(' ') {
        if let Some((n, u)) = amount.split_once(' ') {
            if u == unit || used == 0 {
                first = n;
            }
        }
    }
    format!("{first} / {capacity}")
}

impl Card {
    fn cpu(cpu: Cpu) -> Self {
        let cores = cpu.cores.map_or_else(
            || UNKNOWN.into(),
            |n| {
                if cpu.logical {
                    format!("{n} vCPU")
                } else {
                    format!("{n} 核")
                }
            },
        );
        let temp = temperature(cpu.temperature);
        Self {
            device: Device::Cpu,
            name: "CPU".into(),
            model: cpu.model.into(),
            usage: cpu.usage,
            hint: cores.clone().into(),
            temperature: Some(temp.clone().into()),
            facts: vec![
                ("使用率", percent(cpu.usage)),
                ("温度", temp),
                ("核心数", cores),
                (
                    "当前频率",
                    cpu.mhz.map_or_else(
                        || UNKNOWN.into(),
                        |v| format!("{:.2} GHz", v as f64 / 1000.),
                    ),
                ),
            ],
            health: None,
        }
    }
    fn memory(ram: Memory) -> Self {
        let used = size_pair(ram.used(), ram.total);
        let swap = if ram.swap_total == Some(0) {
            "未启用".into()
        } else {
            size_pair(ram.swap_used(), ram.swap_total)
        };
        Self {
            device: Device::Memory,
            name: "RAM".into(),
            usage: ratio(ram.used(), ram.total),
            model: ram.kind.into(),
            hint: used.clone().into(),
            temperature: None,
            facts: vec![
                (
                    "可用",
                    ram.available.map_or_else(|| UNKNOWN.into(), format_size),
                ),
                ("频率", ram.speed.unwrap_or_else(|| UNKNOWN.into())),
                ("已用 / 总量", used),
                ("交换分区", swap),
            ],
            health: None,
        }
    }
    fn gpu(index: usize, gpu: Gpu) -> Self {
        let vram = size_pair(gpu.vram_used, gpu.vram_total);
        let temp = temperature(gpu.temperature);
        Self {
            device: Device::Gpu(gpu.id),
            name: format!("GPU {index}").into(),
            model: gpu.model.into(),
            usage: gpu.usage,
            hint: vram.clone().into(),
            temperature: Some(temp.clone().into()),
            facts: vec![
                ("使用率", percent(gpu.usage)),
                ("温度", temp),
                ("显存占用", vram),
            ],
            health: None,
        }
    }
    fn disk(name: String, disk: Disk) -> Self {
        let mounts = disk.mounts.join("、");
        let capacity = size_pair(Some(disk.used), Some(disk.total));
        Self {
            name: name.into(),
            model: format!("{}  ·  {mounts}", disk.device).into(),
            device: Device::Disk(disk.device),
            usage: ratio(Some(disk.used), Some(disk.total)),
            hint: capacity.clone().into(),
            temperature: None,
            facts: vec![
                ("读取", rate(disk.read_per_sec)),
                ("写入", rate(disk.write_per_sec)),
                ("已用 / 容量", capacity),
            ],
            health: disk.healthy,
        }
    }

    fn appearance(&self, p: Palette) -> (&'static str, u32) {
        match self.device {
            Device::Cpu => ("cpu", p.accent),
            Device::Memory => ("ram", mix(p.accent, p.ansi[5], 0.55)),
            Device::Gpu(_) => ("gpu", mix(p.online, p.ansi[6], 0.55)),
            Device::Disk(_) => ("hard-drive", p.warn),
        }
    }
}

fn mix(a: u32, b: u32, weight: f32) -> u32 {
    u32::from(rgb(a).blend(rgb(b).alpha(weight))) >> 8
}

struct Layout {
    p: Palette,
    compact: bool,
    narrow: bool,
    short: bool,
    muted: u32,
    good: u32,
}

impl Layout {
    fn metadata(&self, t: &Session) -> Div {
        let p = self.p;
        let state = &t.performance;
        let (status, glyph, tone) = if !t.term.online {
            ("未连接", "plug", p.quiet)
        } else if state.paused {
            ("采样已暂停", "circle-pause", p.warn)
        } else if state.error.is_some() {
            ("更新失败", "circle-x", p.bad)
        } else if state.updated.is_none() {
            ("采样中…", "clock", p.quiet)
        } else {
            ("每 2 秒更新", "clock", self.good)
        };
        let (time, hint) = match state.updated {
            Some(at) => {
                let text = at.format("%H:%M:%S").to_string();
                let hint = format!("{status} · 上次更新 {text}（本地时间）");
                (text, hint)
            }
            None => (status.to_owned(), status.to_owned()),
        };
        let item = |id: &'static str, hint: String| {
            let hint = SharedString::from(hint);
            let group = row()
                .id(id)
                .role(Role::Group)
                .aria_label(hint.clone())
                .gap(px(if self.narrow { 5. } else { 6. }))
                .tooltip(move |_, c| c.new(|_| Hint(hint.clone(), p)).into());
            #[cfg(feature = "smoke")]
            let group = group.child(super::smoke::track_control(id.into()));
            group
        };
        let os = if state.os.is_empty() {
            "—".into()
        } else {
            state.os.clone()
        };
        // Equal flexible sides keep the OS centered. The clock keeps its
        // intrinsic width; only the username and OS may be ellipsized.
        row()
            .mx(px(if self.compact { 12. } else { 17. }))
            .h(px(35.))
            .line_height(px(18.))
            .flex_shrink_0()
            .gap(px(if self.compact { 8. } else { 12. }))
            .child(
                item("performance-user", format!("登录用户 · {}", t.c.username))
                    .flex_1()
                    .min_w_0()
                    .child(ico("user-round", 14., self.muted))
                    .child(
                        label(t.c.username.clone(), 12., mix(p.dim, p.text, 0.72))
                            .font_weight(FontWeight::MEDIUM)
                            .min_w_0()
                            .truncate(),
                    ),
            )
            .child(
                item("performance-os", format!("操作系统 · {os}"))
                    .max_w(relative(0.42))
                    .min_w_0()
                    .child(ico("monitor", 14., self.muted))
                    .child(label(os, 12., p.dim).min_w_0().truncate()),
            )
            .child(
                item("performance-time", hint)
                    .flex_1()
                    .justify_end()
                    .child(ico(glyph, 14., tone))
                    .child(
                        label(time, 12., if state.paused { tone } else { p.dim })
                            .when(state.updated.is_some(), |v| v.font_family("Consolas"))
                            .whitespace_nowrap()
                            .flex_shrink_0(),
                    ),
            )
    }

    fn card(
        &self,
        card: &Card,
        index: usize,
        selected: bool,
        cx: &Context<Rusth>,
    ) -> Stateful<Div> {
        let p = self.p;
        let (glyph, tone) = card.appearance(p);
        let inset = if self.compact { 9. } else { 12. };
        let value = percent(card.usage);
        let amount = label(value.clone(), if self.compact { 14. } else { 15. }, p.text)
            .font_weight(FontWeight::SEMIBOLD)
            .flex_shrink_0();
        let title = row()
            .w_full()
            .h(px(20.))
            .gap(px(if self.compact { 5. } else { 7. }))
            .child(ico(glyph, if self.narrow { 14. } else { 16. }, tone))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .child(card.name.clone()),
            )
            .child(amount);
        let bar = div()
            .h(px(4.))
            .w_full()
            .rounded_full()
            .overflow_hidden()
            .bg(rgb(p.edge).alpha(if selected { 0.46 } else { 0.39 }))
            .when_some(card.usage, |track, usage| {
                track.child(div().h_full().rounded_full().bg(rgb(tone)).with_spring(
                    ("perf-bar", index),
                    SpringAnimation::new(SpringConfig::new(450., 43., 1.)).to(usage / 100.),
                    |d, width| d.w(relative(width.clamp(0., 1.))),
                ))
            });
        let muted = if selected {
            mix(p.text, p.selected, 0.14)
        } else {
            self.muted
        };
        // A mixed-unit VRAM pair (e.g. 947.5 MB / 24 GB) shares this row
        // with a non-shrinking temperature. Keep both units at narrow widths.
        let (summary, size) = if matches!(card.device, Device::Gpu(_)) && card.hint.len() > 12 {
            if self.compact {
                (card.hint.replace(' ', "").into(), 11.)
            } else {
                (card.hint.replace(" / ", "/").into(), 12.)
            }
        } else {
            (card.hint.clone(), 12.)
        };
        let mut description = format!("{}，{}，{}", card.name, value, card.hint);
        let hint = row()
            .w_full()
            .h(px(17.))
            .line_height(px(17.))
            .gap(px(if self.compact { 4. } else { 6. }))
            .child(label(summary, size, muted).flex_1().min_w_0().truncate())
            .when_some(card.temperature.clone(), |line, temp| {
                description.push_str(&format!("，温度{temp}"));
                let text = if temp.as_ref() == UNKNOWN {
                    "— °C".into()
                } else {
                    temp
                };
                let reading = label(text, 12., muted).flex_shrink_0().whitespace_nowrap();
                #[cfg(feature = "smoke")]
                let reading =
                    reading.child(super::smoke::track_control(format!("device-temp-{index}")));
                line.child(reading)
            });
        action(cx, ("device", index), move |a, w, c| {
            if let Some(t) = a.tab(a.active) {
                t.performance.pick(index);
                w.focus(&a.file_focus, c);
            }
        })
        .aria_label(description)
        .aria_selected(selected)
        .flex_col()
        .min_w_0()
        .rounded(px(9.))
        .px(px(if self.narrow { 7. } else { inset }))
        .py(px(if self.short { 8. } else { inset }))
        .gap(px(if self.short { 5. } else { 8. }))
        .when_else(
            selected,
            |b| b.bg(rgb(p.hover)).text_color(rgb(p.text)),
            |b| {
                b.bg(rgb(p.field))
                    .text_color(rgb(p.dim))
                    .hover(move |h| h.bg(sidebar_hover(p)).text_color(rgb(p.text)))
            },
        )
        .child(title)
        .child(bar)
        .child(hint)
    }

    fn details(&self, card: &Card) -> Div {
        let p = self.p;
        let (glyph, tone) = card.appearance(p);
        let model = card.model.clone();
        let header = row()
            .gap(px(7.))
            .h(px(22.))
            .mb(px(if self.short { 8. } else { 12. }))
            .child(ico(glyph, 17., tone))
            .child(
                label(card.name.clone(), 13., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_shrink_0(),
            )
            .when(!model.is_empty(), |header| {
                header.child(
                    label(model.clone(), 12., p.dim)
                        .id("device-model")
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .truncate()
                        .tooltip(move |_, c| c.new(|_| Hint(model.clone(), p)).into()),
                )
            });
        let fact = |name| {
            row()
                .justify_between()
                .gap(px(6.))
                .h(px(if self.short { 27. } else { 32. }))
                .child(label(name, 12., self.muted))
        };
        let mut details = col()
            .flex_shrink_0()
            .mx(px(3.))
            .pt(px(if self.short { 11. } else { 16. }))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(header);
        for (name, value) in &card.facts {
            details = details.child(fact(*name).child(label(value.clone(), 13., p.text)));
        }
        if matches!(card.device, Device::Disk(_)) {
            let health = match card.health {
                Some(true) => row()
                    .gap(px(4.))
                    .child(ico("circle-check", 13., self.good))
                    .child(label("良好", 13., self.good)),
                Some(false) => row()
                    .gap(px(4.))
                    .child(ico("circle-x", 13., p.bad))
                    .child(label("异常", 13., p.bad)),
                None => label("未检测", 12., self.muted),
            };
            let hint = if card.health.is_none() {
                "主机未返回 SMART 健康状态，请检查 smartctl 和设备读取权限"
            } else {
                "SMART 健康状态"
            };
            details = details.child(
                fact("健康状态").child(
                    health
                        .id("disk-health")
                        .tooltip(move |_, c| c.new(|_| Hint(hint.into(), p)).into()),
                ),
            );
        }
        details
    }
}

impl Rusth {
    pub(super) fn performance_panel(
        &self,
        panel: Div,
        t: &Session,
        width: f32,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.p;
        let state = &t.performance;
        let compact = width <= 339.;
        let short = w.viewport_size().height <= px(735.);
        let ui = Layout {
            p,
            compact,
            narrow: width <= 303.,
            short,
            muted: mix(p.quiet, p.dim, 0.2),
            good: mix(p.online, p.text, 0.25),
        };
        let panel = panel.child(ui.metadata(t));
        let mut body = col()
            .id(("performance", t.id))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .px(px(if compact { 11. } else { 14. }))
            .pb(px(12.));
        if let Some(card) = state.cards.get(state.selected) {
            let grid = div()
                .grid()
                .grid_cols(2)
                .w_full()
                .flex_shrink_0()
                .pt(px(8.))
                .pb(px(if short { 11. } else { 16. }))
                .gap(px(if compact || short { 6. } else { 8. }))
                .children(
                    state
                        .cards
                        .iter()
                        .enumerate()
                        .map(|(i, item)| ui.card(item, i, i == state.selected, cx)),
                );
            body = body.child(grid).child(ui.details(card));
        } else if state.error.is_none() {
            let text = if !t.term.online {
                "等待主机连接"
            } else if state.paused {
                "采样已暂停"
            } else {
                "正在读取主机性能…"
            };
            body = body.child(label(text, 13., p.dim).mt(px(36.)).text_center());
        }
        if let Some(error) = state.error {
            let message = if state.updated.is_some() {
                format!("{error}，当前显示上次读数")
            } else {
                error.to_string()
            };
            body = body.child(label(message, 12., p.dim).m(px(12.)).text_center());
        }
        panel.child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{percent, rate, size_pair, Card, Cpu, Disk, Gpu, Memory, Snapshot, State, UNKNOWN};

    #[test]
    fn disk_summary_uses_space_and_keeps_mounts_in_details() {
        let gib = 1 << 30;
        let card = Card::disk(
            "SSD 0".into(),
            Disk {
                device: "nvme0n1".into(),
                mounts: vec!["/".into(), "/data".into()],
                ssd: true,
                used: 412 * gib,
                total: 931 * gib,
                ..Default::default()
            },
        );
        assert_eq!(card.hint.as_ref(), "412 / 931 GB");
        assert_eq!(card.model.as_ref(), "nvme0n1  ·  /、/data");
        assert!(card.temperature.is_none());
    }

    #[test]
    fn device_temperatures_are_independent_of_the_summary() {
        let cpu = Card::cpu(Cpu {
            cores: Some(16),
            temperature: Some(52.8),
            ..Default::default()
        });
        assert_eq!(cpu.hint.as_ref(), "16 核");
        assert_eq!(cpu.temperature.as_deref(), Some("53 °C"));
        let gpu = Card::gpu(
            1,
            Gpu {
                vram_used: Some(4 << 30),
                vram_total: Some(24 << 30),
                temperature: Some(46.),
                ..Default::default()
            },
        );
        assert_eq!(gpu.hint.as_ref(), "4 / 24 GB");
        assert_eq!(gpu.temperature.as_deref(), Some("46 °C"));
        assert_eq!(
            Card::gpu(0, Gpu::default()).temperature.as_deref(),
            Some(UNKNOWN)
        );
        assert!(Card::memory(Memory::default()).temperature.is_none());
    }

    #[test]
    fn selection_tracks_hardware_across_inventory_changes() {
        let snapshot = |ids: &[&str]| Snapshot {
            gpus: ids
                .iter()
                .map(|id| Gpu {
                    id: (*id).into(),
                    ..Default::default()
                })
                .collect(),
            disks: vec![Disk {
                device: "nvme0n1".into(),
                ssd: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut state = State::default();
        state.update(snapshot(&["nvidia0", "nvidia1"]));
        state.pick(3);
        assert_eq!(state.cards[state.selected].name.as_ref(), "GPU 1");
        state.update(snapshot(&["nvidia1"]));
        assert_eq!(state.selected, 2);
        state.pick(3);
        state.update(snapshot(&["nvidia0", "nvidia1", "card2"]));
        assert_eq!(state.selected, 5);
        assert_eq!(state.cards[state.selected].name.as_ref(), "SSD 0");
        state.pick(4);
        state.update(snapshot(&[]));
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn labels_distinguish_missing_disabled_and_idle() {
        let gib = 1 << 30;
        assert_eq!(percent(None), "—");
        assert_eq!(percent(Some(0.)), "0%");
        assert_eq!(percent(Some(0.1)), "<1%");
        assert_eq!(rate(None), UNKNOWN);
        assert_eq!(rate(Some(0)), "0 B/s");
        assert_eq!(size_pair(Some(0), Some(8 * gib)), "0 / 8 GB");
        assert_eq!(size_pair(Some(gib / 2), Some(8 * gib)), "512 MB / 8 GB");
        assert_eq!(size_pair(None, Some(8 * gib)), "— / 8 GB");
        let ram = Card::memory(Memory {
            swap_total: Some(0),
            ..Default::default()
        });
        assert_eq!(ram.usage, None);
        assert_eq!(ram.facts.last().unwrap().1, "未启用");
        assert_eq!(
            Card::memory(Memory::default()).facts.last().unwrap().1,
            UNKNOWN
        );
    }
}
