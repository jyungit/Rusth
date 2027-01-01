//! Demand-driven Linux metrics on one non-PTY channel of the existing SSH session.
use crate::ssh::{request_accepted, SshSession};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::oneshot,
    time::timeout,
};

#[derive(Debug, Default)]
pub struct Snapshot {
    pub os: String,
    pub cpu: Cpu,
    pub memory: Memory,
    pub gpus: Vec<Gpu>,
    pub disks: Vec<Disk>,
}

#[derive(Debug, Default)]
pub struct Cpu {
    pub model: String,
    pub cores: Option<u32>,
    pub logical: bool,
    pub usage: Option<f32>,
    pub mhz: Option<u32>,
    pub temperature: Option<f32>,
}

#[derive(Debug, Default)]
pub struct Memory {
    pub kind: String,
    pub speed: Option<String>,
    pub total: Option<u64>,
    pub available: Option<u64>,
    pub swap_total: Option<u64>,
    pub swap_free: Option<u64>,
}

impl Memory {
    pub fn used(&self) -> Option<u64> {
        self.total?.checked_sub(self.available?)
    }

    pub fn swap_used(&self) -> Option<u64> {
        self.swap_total?.checked_sub(self.swap_free?)
    }
}

#[derive(Debug, Default)]
pub struct Gpu {
    pub id: String,
    pub model: String,
    pub usage: Option<f32>,
    pub temperature: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
}

#[derive(Debug, Default)]
pub struct Disk {
    pub device: String,
    pub ssd: bool,
    pub mounts: Vec<String>,
    pub total: u64,
    pub used: u64,
    pub read_per_sec: Option<u64>,
    pub write_per_sec: Option<u64>,
    pub healthy: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProbeError {
    #[error("目前仅支持 Linux 主机")]
    Unsupported,
    #[error("请检查远端是否允许 SSH 执行命令并支持 sh")]
    Channel,
    #[error("请检查远端的 /proc 读取权限和 awk 命令")]
    Unavailable,
    #[error("读取性能数据超时")]
    Timeout,
    #[error("远端返回的性能数据不完整")]
    Invalid,
}

// The stream closes its channel on drop, including cancellation and timeouts.
// Only fixed tokens go over stdin after the script has signalled readiness.
pub struct Probe {
    stream: BufReader<russh::ChannelStream<russh::client::Msg>>,
    previous: Option<Counters>,
    inventory: Option<Instant>,
}

const DEADLINE: Duration = Duration::from_secs(6);
const MAX_FRAME: u64 = 128 * 1024;

async fn frame(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<String, ProbeError> {
    let mut reply = Vec::new();
    reader
        .take(MAX_FRAME)
        .read_until(0, &mut reply)
        .await
        .map_err(|_| ProbeError::Channel)?;
    if reply.pop() != Some(0) {
        return Err(ProbeError::Invalid);
    }
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

impl SshSession {
    // An SSH open request cannot be withdrawn before the server replies with
    // a channel id. If the panel goes away mid-handshake, finish that step
    // and close the late channel. Only a live receiver can send the script.
    async fn performance_stream(
        &self,
    ) -> Result<russh::ChannelStream<russh::client::Msg>, ProbeError> {
        let handle = self.handle.clone();
        let (mut reply, opened) = oneshot::channel();
        tokio::spawn(async move {
            // Allow a late reply after the UI deadline, but do not retain
            // the session indefinitely if the server never confirms.
            let Ok(Ok(mut channel)) = timeout(DEADLINE * 2, handle.channel_open_session()).await
            else {
                return;
            };
            let accepted = tokio::select! {
                biased;
                _ = reply.closed() => false,
                ok = async {
                    channel.exec(true, "sh -s").await.is_ok() && request_accepted(&mut channel).await
                } => ok,
            };
            if accepted {
                let _ = reply.send(channel.into_stream());
            } else {
                let _ = channel.close().await;
            }
        });
        opened.await.map_err(|_| ProbeError::Channel)
    }

    pub async fn performance_probe(&self) -> Result<Probe, ProbeError> {
        timeout(DEADLINE, async {
            let mut stream = BufReader::new(self.performance_stream().await?);
            let script = include_str!("shell/performance.sh").replace("\r\n", "\n");
            stream
                .write_all(script.as_bytes())
                .await
                .map_err(|_| ProbeError::Channel)?;
            match frame(&mut stream).await?.lines().last() {
                Some("ready") => Ok(Probe {
                    stream,
                    previous: None,
                    inventory: None,
                }),
                Some("unsupported") => Err(ProbeError::Unsupported),
                Some("unavailable") => Err(ProbeError::Unavailable),
                _ => Err(ProbeError::Invalid),
            }
        })
        .await
        .map_err(|_| ProbeError::Timeout)?
    }
}

impl Probe {
    /// Discard this probe on error. An interrupted read can leave a partial frame.
    pub async fn sample(&mut self, manual: bool) -> Result<Snapshot, ProbeError> {
        let full = manual
            || self
                .inventory
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(300));
        let command: &[u8] = if full { b"full\n" } else { b"sample\n" };
        let reply = timeout(DEADLINE, async {
            self.stream
                .write_all(command)
                .await
                .map_err(|_| ProbeError::Channel)?;
            frame(&mut self.stream).await
        })
        .await
        .map_err(|_| ProbeError::Timeout)??;
        let snapshot = parse(&reply, &mut self.previous)?;
        if full {
            self.inventory = Some(Instant::now());
        }
        Ok(snapshot)
    }
}

// Keep counters as integers until after subtraction. CPU guest times are
// already included in user/nice. Disk statistics count 512-byte sectors.
#[derive(Default, Debug)]
struct Counters {
    uptime: f64,
    cpu: Option<(u64, u64)>,
    sectors: HashMap<String, (u64, u64)>,
}

fn cpu_ticks(fields: &str) -> Option<(u64, u64)> {
    let ticks = fields
        .split_ascii_whitespace()
        .take(8)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let total = ticks.iter().try_fold(0u64, |a, b| a.checked_add(*b))?;
    let idle = ticks
        .get(3)?
        .checked_add(ticks.get(4).copied().unwrap_or(0))?;
    Some((total, idle))
}

fn rates(current: &Counters, old: &Counters, data: &mut Snapshot) {
    let elapsed = current.uptime - old.uptime;
    if !(0.01..=30.).contains(&elapsed) {
        return;
    }
    data.cpu.usage = (|| {
        let (total, idle) = current.cpu?;
        let (t, i) = old.cpu?;
        let ticks = total.checked_sub(t)?;
        let busy = ticks.checked_sub(idle.checked_sub(i)?)?;
        (ticks > 0).then(|| 100. * busy as f32 / ticks as f32)
    })();
    for disk in &mut data.disks {
        if let (Some((read, write)), Some((r, w))) = (
            current.sectors.get(&disk.device),
            old.sectors.get(&disk.device),
        ) {
            let per_sec = |n: u64| (n as f64 * 512. / elapsed).round() as u64;
            disk.read_per_sec = read.checked_sub(*r).map(per_sec);
            disk.write_per_sec = write.checked_sub(*w).map(per_sec);
        }
    }
}

fn clean(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}

fn positive(s: &str) -> Option<u32> {
    s.parse().ok().filter(|n| *n > 0)
}

fn bytes(s: &str, unit: u64) -> Option<u64> {
    s.trim().parse::<u64>().ok()?.checked_mul(unit)
}

fn reading(s: &str, scale: f32, min: f32, max: f32) -> Option<f32> {
    let value = s.trim().parse::<f32>().ok()? / scale;
    (min..=max).contains(&value).then_some(value)
}

fn gpu(fields: &[&str]) -> Option<Gpu> {
    let (id, usage, temp, used, total, model, unit, scale) = match fields {
        ["nvidia", row] => {
            let mut csv = row.splitn(6, ',').map(str::trim);
            let index = csv.next()?.parse::<u32>().ok()?;
            (
                format!("nvidia{index}"),
                csv.next()?,
                csv.next()?,
                csv.next()?,
                csv.next()?,
                csv.next()?,
                1024 * 1024,
                1.,
            )
        }
        ["drm", card, usage, temp, used, total, model] => {
            let index = card.strip_prefix("card")?.parse::<u32>().ok()?;
            (
                format!("card{index}"),
                *usage,
                *temp,
                *used,
                *total,
                *model,
                1,
                1000.,
            )
        }
        _ => return None,
    };
    let vram_total = bytes(total, unit).filter(|v| *v > 0);
    Some(Gpu {
        id,
        model: clean(model),
        usage: reading(usage, 1., 0., 100.),
        temperature: reading(temp, scale, -60., 200.),
        vram_used: bytes(used, unit).filter(|n| vram_total.is_none_or(|t| *n <= t)),
        vram_total,
    })
}

fn parse(reply: &str, previous: &mut Option<Counters>) -> Result<Snapshot, ProbeError> {
    let body = reply.strip_suffix("\nend").ok_or(ProbeError::Invalid)?;
    let mut data = Snapshot::default();
    let mut counters = None;
    let mut baseline = None;
    let mut mem = HashMap::new();
    let mut mounts = HashSet::new();
    let mut health = HashMap::new();
    for line in body.lines() {
        let fields: Vec<_> = line.split('\t').take(9).collect();
        match fields.as_slice() {
            ["os", name] => data.os = clean(name),
            ["ticks", up, ticks] => {
                // The initial reply includes its own baseline, so the first
                // paint already has rates without using lifetime averages.
                baseline = counters.take();
                counters = up
                    .parse::<f64>()
                    .ok()
                    .filter(|u| u.is_finite() && *u >= 0.)
                    .map(|uptime| Counters {
                        uptime,
                        cpu: cpu_ticks(ticks),
                        ..Default::default()
                    });
            }
            ["io", device, read, write] => {
                if let (Some(c), Ok(r), Ok(w)) = (counters.as_mut(), read.parse(), write.parse()) {
                    c.sectors.insert(clean(device), (r, w));
                }
            }
            ["cpu", count, cores, vm, mhz, model] => {
                data.cpu.logical = *vm == "1" || positive(cores).is_none();
                data.cpu.cores = positive(if data.cpu.logical { count } else { cores });
                data.cpu.mhz = positive(mhz);
                data.cpu.model = clean(model);
            }
            ["khz", freq] if data.cpu.mhz.is_none() => {
                data.cpu.mhz = positive(freq).map(|v| v / 1000).filter(|v| *v > 0);
            }
            ["temp", raw] => {
                if let Some(temp) = reading(raw, 1000., -60., 200.) {
                    data.cpu.temperature = Some(data.cpu.temperature.map_or(temp, |v| v.max(temp)));
                }
            }
            ["mem", key, value] => {
                if let Some(n) = bytes(value, 1024) {
                    mem.insert(*key, n);
                }
            }
            ["dimm", kind, speed] => {
                data.memory.kind = clean(kind);
                if let Some((n, unit @ ("MHz" | "MT/s"))) = speed.split_once(' ') {
                    data.memory.speed = positive(n).map(|v| format!("{v} {unit}"));
                }
            }
            ["nvidia" | "drm", ..] if data.gpus.len() < 64 => {
                if let Some(card) = gpu(&fields) {
                    if !data.gpus.iter().any(|g| g.id == card.id) {
                        data.gpus.push(card);
                    }
                }
            }
            ["fs", device, id, rota, total, used, mount] if data.disks.len() < 128 => {
                let (Some(total), Some(used)) = (bytes(total, 1024), bytes(used, 1024)) else {
                    continue;
                };
                if total == 0 || used > total || !mount.starts_with('/') || device.is_empty() {
                    continue;
                }
                // Do not count bind mounts or Btrfs subvolumes twice.
                if !mounts.insert(if *id == "-" { *mount } else { *id }) {
                    continue;
                }
                let name = clean(device);
                let index = data
                    .disks
                    .iter()
                    .position(|d| d.device == name)
                    .unwrap_or_else(|| {
                        data.disks.push(Disk {
                            ssd: *rota == "0"
                                && !name.starts_with("vd")
                                && !name.starts_with("dm-"),
                            device: name,
                            ..Default::default()
                        });
                        data.disks.len() - 1
                    });
                let disk = &mut data.disks[index];
                let Some(capacity) = disk.total.checked_add(total) else {
                    continue;
                };
                disk.total = capacity;
                disk.used += used;
                disk.mounts.push(clean(mount));
            }
            ["smart", name, state @ ("good" | "bad")] => {
                health.insert(*name, *state == "good");
            }
            _ => {}
        }
    }
    let ram = &mut data.memory;
    ram.total = mem.get("MemTotal:").copied().filter(|v| *v > 0);
    ram.available = mem
        .get("MemAvailable:")
        .copied()
        .or_else(|| {
            // Linux kernels before MemAvailable exposed only a rough breakdown.
            let free = mem
                .get("MemFree:")?
                .checked_add(*mem.get("Buffers:")?)?
                .checked_add(*mem.get("Cached:")?)?
                .checked_add(*mem.get("SReclaimable:").unwrap_or(&0))?;
            free.checked_sub(*mem.get("Shmem:").unwrap_or(&0))
        })
        .filter(|n| ram.total.is_some_and(|t| *n <= t));
    ram.swap_total = mem.get("SwapTotal:").copied();
    ram.swap_free = mem
        .get("SwapFree:")
        .copied()
        .filter(|n| ram.swap_total.is_some_and(|t| *n <= t));
    for disk in &mut data.disks {
        disk.healthy = health.get(disk.device.as_str()).copied();
        disk.mounts.sort();
    }
    data.disks
        .sort_by_key(|disk| !disk.mounts.iter().any(|m| m == "/"));
    if let (Some(current), Some(old)) = (&counters, baseline.as_ref().or(previous.as_ref())) {
        rates(current, old, &mut data);
    }
    if data.cpu.usage.is_none() && data.cpu.cores.is_none() && data.memory.total.is_none() {
        return Err(ProbeError::Invalid);
    }
    *previous = counters;
    Ok(data)
}

#[cfg(test)]
mod tests;
