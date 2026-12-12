//! 在未安装 nightly/cargo-fuzz 的机器上也能重复运行。
use std::time::{Duration, Instant};

use chimera_testkit::built_fixtures;

#[path = "../../../fuzz/fuzz_targets/exercise.rs"]
mod exercise;

#[test]
#[ignore = "定时随机变异，CHIMERA_FUZZ_SECONDS 指定秒数（默认 3600）"]
fn timed_mutations() {
    let seconds = std::env::var("CHIMERA_FUZZ_SECONDS").map_or(3600, |s| s.parse::<u64>().unwrap());
    let seeds: Vec<_> = built_fixtures("chmcmd")
        .unwrap()
        .iter()
        .map(|f| std::fs::read(f.chm_path()).unwrap())
        .collect();
    assert!(!seeds.is_empty() && seeds.iter().all(|s| exercise::run(s)));
    let mut state = 0x4348_4d00_0000_0001;
    let mut pick = |n: usize| (exercise::next(&mut state) as usize) % n;
    let started = Instant::now();
    let (mut count, mut opened) = (0u64, 0u64);
    let mut report = Duration::from_secs(600);
    while started.elapsed() < Duration::from_secs(seconds) {
        let mut data = seeds[pick(seeds.len())].clone();
        let mode = pick(10);
        if mode == 0 {
            data.truncate(pick(data.len()));
        } else if mode == 1 {
            data.truncate(pick(1024));
            for byte in &mut data {
                *byte = pick(256) as u8;
            }
        } else {
            // 增加对靠近文件尾部的 ResetTable、压缩数据的覆盖。
            let first = if mode <= 4 {
                data.len().saturating_sub(3072)
            } else {
                0
            };
            for _ in 0..=pick(5) {
                let pos = first + pick(data.len() - first);
                let end = (pos + 1 + pick(16)).min(data.len());
                match pick(5) {
                    0 => data[pos..end].fill(0xff),
                    1 => data[pos..end].fill(0),
                    2 => data[pos] = pick(256) as u8,
                    _ => data[pos] ^= 1 << pick(8),
                }
            }
        }
        opened += u64::from(exercise::run(&data));
        count += 1;
        if started.elapsed() >= report {
            println!(
                "已运行 {} 秒，输入 {count}，进入读取 {opened}",
                started.elapsed().as_secs()
            );
            report += Duration::from_secs(600);
        }
    }
    println!(
        "变异耗时 {:?}，输入 {count}，进入读取 {opened}",
        started.elapsed()
    );
    assert!(count > 0 && opened > 0);
}
