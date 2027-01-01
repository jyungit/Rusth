use super::*;

const MIB: u64 = 1024 * 1024;

#[test]
fn first_and_later_samples_use_deltas_not_boot_averages() {
    let mut last = None;
    let s = parse(
        "os\tUbuntu 24.04\ncpu\t16\t8\t0\t3520\tExample CPU\n\
         ticks\t80.25\t100 2 10 800 50 1 3 0 80 2\nio\tnvme0n1\t10000004\t100\n\
         fs\tnvme0n1\t259:1\t0\t1000\t500\t/\n\
         ticks\t80.75\t108 2 12 825 55 1 3 0 88 2\nio\tnvme0n1\t10000006\t104\n\
         temp\t42000\ntemp\t51500\nend",
        &mut last,
    )
    .unwrap();
    assert_eq!(s.os, "Ubuntu 24.04");
    assert_eq!(s.cpu.cores, Some(8));
    assert!(!s.cpu.logical);
    assert_eq!(s.cpu.mhz, Some(3520));
    assert_eq!(s.cpu.temperature, Some(51.5));
    assert_eq!(s.cpu.usage, Some(25.));
    assert_eq!(s.disks[0].read_per_sec, Some(2048));
    assert_eq!(s.disks[0].write_per_sec, Some(4096));
    let next = parse(
        "cpu\t4\t4\t1\t0\tVM\nkhz\t2400000\n\
         fs\tnvme0n1\t259:1\t0\t1000\t501\t/\n\
         ticks\t82.75\t108 2 12 900 55 1 3 0\nio\tnvme0n1\t10000006\t106\nend",
        &mut last,
    )
    .unwrap();
    assert!(next.cpu.logical);
    assert_eq!(next.cpu.cores, Some(4));
    assert_eq!(next.cpu.mhz, Some(2400));
    assert_eq!(next.cpu.usage, Some(0.));
    assert_eq!(next.disks[0].read_per_sec, Some(0));
    assert_eq!(next.disks[0].write_per_sec, Some(512));
}

#[test]
fn ram_prefers_available_and_preserves_swap_and_dimm_units() {
    let ram = parse(
        "mem\tMemTotal:\t8192\nmem\tMemAvailable:\t3072\nmem\tMemFree:\t1024\n\
         mem\tSwapTotal:\t2048\nmem\tSwapFree:\t512\ndimm\tDDR5\t5600 MT/s\nend",
        &mut None,
    )
    .unwrap()
    .memory;
    assert_eq!(ram.used(), Some(5 * MIB));
    assert_eq!(ram.available, Some(3 * MIB));
    assert_eq!(ram.swap_used(), Some(1536 * 1024));
    assert_eq!(ram.kind, "DDR5");
    assert_eq!(ram.speed.as_deref(), Some("5600 MT/s"));
    let old = parse(
        "mem\tMemTotal:\t8192\nmem\tMemFree:\t1024\nmem\tBuffers:\t512\n\
         mem\tCached:\t2048\nmem\tSReclaimable:\t1024\nmem\tShmem:\t512\n\
         mem\tSwapTotal:\t0\nmem\tSwapFree:\t0\ndimm\tDDR4\t1600 MHz\nend",
        &mut None,
    )
    .unwrap()
    .memory;
    assert_eq!(old.used(), Some(4 * MIB));
    assert_eq!(old.swap_used(), Some(0));
    assert_eq!(old.speed.as_deref(), Some("1600 MHz"));
}

#[test]
fn mixed_graphics_skip_duplicate_cards_and_keep_partial_readings() {
    let gpus = parse(
        "mem\tMemTotal:\t1024\n\
         nvidia\t0, 73, 65, 5120, 8192, NVIDIA A, Rev 2\n\
         nvidia\t1, [N/A], N/A, 0, 24576, NVIDIA B\n\
         nvidia\t1, 100, 100, 100, 100, duplicate\n\
         drm\tcard2\t34\t48500\t1048576\t8388608\tAMD Radeon\n\
         drm\tcard2-DP-1\t34\t48500\t1048576\t8388608\tconnector\n\
         drm\tcard3\t-\t-\t-\t-\tIntel Graphics\nend",
        &mut None,
    )
    .unwrap()
    .gpus;
    assert_eq!(gpus.len(), 4);
    assert_eq!(gpus[0].model, "NVIDIA A, Rev 2");
    assert_eq!(gpus[0].temperature, Some(65.));
    assert_eq!(gpus[0].vram_used, Some(5120 * MIB));
    assert_eq!(gpus[1].id, "nvidia1");
    assert_eq!(gpus[1].usage, None);
    assert_eq!(gpus[1].temperature, None);
    assert_eq!(gpus[1].vram_used, Some(0));
    assert_eq!(gpus[2].usage, Some(34.));
    assert_eq!(gpus[2].temperature, Some(48.5));
    assert_eq!(gpus[2].vram_total, Some(8 * MIB));
    assert_eq!(gpus[3].vram_total, None);
}

#[test]
fn disks_group_partitions_once_and_health_is_never_assumed() {
    let disks = parse(
        "mem\tMemTotal:\t1024\nsmart\tnvme0n1\tgood\nsmart\tsdb\tbad\n\
         fs\tsdb\t8:17\t1\t8192\t1024\t/data with spaces\n\
         fs\tnvme0n1\t259:1\t0\t1024\t64\t/boot\n\
         fs\tnvme0n1\t259:2\t0\t4096\t2048\t/\n\
         fs\tnvme0n1\t259:2\t0\t4096\t2048\t/bind\n\
         fs\tvda\t252:1\t0\t4096\t3000\t/虚拟盘\nend",
        &mut None,
    )
    .unwrap()
    .disks;
    assert_eq!(disks.len(), 3);
    assert_eq!(disks[0].device, "nvme0n1");
    assert!(disks[0].ssd);
    assert_eq!(disks[0].mounts, ["/", "/boot"]);
    assert_eq!(disks[0].total, 5 * MIB);
    assert_eq!(disks[0].used, 2112 * 1024);
    assert_eq!(disks[0].healthy, Some(true));
    assert!(!disks[1].ssd);
    assert_eq!(disks[1].mounts, ["/data with spaces"]);
    assert_eq!(disks[1].healthy, Some(false));
    assert!(!disks[2].ssd);
    assert_eq!(disks[2].healthy, None);
    assert_eq!(disks[2].read_per_sec, None);
}

#[test]
fn bad_readings_are_not_zero_or_plausible_looking_totals() {
    let s = parse(
        "cpu\t2\t0\t0\t-\tProcessor\ntemp\t999000\ntemp\tNaN\n\
         mem\tMemTotal:\t1024\nmem\tMemAvailable:\t1025\n\
         mem\tSwapTotal:\t18446744073709551615\nmem\tSwapFree:\t1\n\
         dimm\t\t0 MHz\nnvidia\t0, 105, -300, 9, 8, card\n\
         fs\tsda\t8:1\t1\t5\t6\t/var\nfs\tsdb\t8:16\t0\t0\t0\t/\nend",
        &mut None,
    )
    .unwrap();
    assert_eq!(s.cpu.usage, None);
    assert_eq!(s.cpu.temperature, None);
    assert_eq!(s.cpu.mhz, None);
    assert_eq!(s.memory.used(), None);
    assert_eq!(s.memory.swap_used(), None);
    assert_eq!(s.memory.speed, None);
    assert_eq!(s.gpus[0].usage, None);
    assert_eq!(s.gpus[0].temperature, None);
    assert_eq!(s.gpus[0].vram_used, None);
    assert!(s.disks.is_empty());
    assert!(matches!(
        parse("cpu\t2\t1\t0\t3000\tx", &mut None),
        Err(ProbeError::Invalid)
    ));
    assert!(matches!(
        parse("unexpected\nend", &mut None),
        Err(ProbeError::Invalid)
    ));
}

#[test]
fn reset_stalled_or_missing_counters_do_not_create_spikes() {
    for (time, cpu, io) in [
        ("101", "1 2 3 4", "0"),
        ("100", "20 2 3 40", "90"),
        ("99", "20 2 3 40", "90"),
        ("150", "20 2 3 40", "90"),
        ("invalid", "20 2 3 40", "90"),
        ("101", "18446744073709551615 1 0 1", "-"),
    ] {
        let mut last = None;
        parse(
            "mem\tMemTotal:\t8\nticks\t100\t10 1 1 40\nio\tsda\t10\t10\nend",
            &mut last,
        )
        .unwrap();
        let now = format!("mem\tMemTotal:\t8\nfs\tsda\t8:1\t0\t100\t5\t/\nticks\t{time}\t{cpu}\nio\tsda\t{io}\t{io}\nend");
        let data = parse(&now, &mut last).unwrap();
        assert_eq!(data.cpu.usage, None);
        assert_eq!(data.disks[0].read_per_sec, None);
        assert_eq!(data.disks[0].write_per_sec, None);
    }
}

#[tokio::test]
async fn channel_framing_keeps_following_samples_and_limits_output() {
    let mut stream = BufReader::with_capacity(3, &b"ready\0sample\nend\0partial"[..]);
    assert_eq!(frame(&mut stream).await.unwrap(), "ready");
    assert_eq!(frame(&mut stream).await.unwrap(), "sample\nend");
    assert_eq!(frame(&mut stream).await, Err(ProbeError::Invalid));
    let oversized = vec![b'-'; MAX_FRAME as usize + 1];
    assert_eq!(
        frame(&mut oversized.as_slice()).await,
        Err(ProbeError::Invalid)
    );
}
