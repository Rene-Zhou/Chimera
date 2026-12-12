//! 只将受信任的原始样本交给 chmlib。真实书的断言、输出均不包含路径和内容。
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chimera_chm::{ChmError, Container, ContainerRead, Entry, FileSource, Limits, Section};
use chimera_testkit::{ChmlibReader, built_fixtures, fixtures_dir};
use sha2::{Digest, Sha256};

// libtest 默认捕获成功测试的 println!。缺书和基准书参与情况在普通 cargo test 中也要可见。
fn report(message: std::fmt::Arguments<'_>) {
    writeln!(std::io::stderr().lock(), "{message}").unwrap();
}

fn open(path: &Path) -> Container {
    Container::open(Arc::new(FileSource::open(path).unwrap()), Limits::default()).unwrap()
}

fn corpus(layer: &str) -> PathBuf {
    std::env::var_os(format!("CHIMERA_CORPUS_{layer}")).map_or_else(
        || fixtures_dir().join(format!("corpus-{}", layer.to_lowercase())),
        PathBuf::from,
    )
}

fn benchmark() -> PathBuf {
    std::env::var_os("CHIMERA_BENCHMARK_CHM")
        .map_or_else(|| corpus("C").join("DND.26.09.13.chm"), PathBuf::from)
}

fn books(layer: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    match fs::read_dir(corpus(layer)) {
        Ok(files) => {
            for file in files {
                let p = file.unwrap().path();
                if p.is_file()
                    && p.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
                {
                    paths.push(p);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("无法枚举语料目录 {e}"),
    }
    paths.sort_unstable();
    paths
}

fn compare(layer: &str, paths: &[PathBuf]) {
    if paths.is_empty() {
        report(format_args!("SKIPPED {layer} 无样本"));
        return;
    }
    let (mut entries, mut bytes, mut differences) = (0, 0u64, 0);
    for path in paths {
        let reference = ChmlibReader::open(path).unwrap();
        let reader = open(path);
        assert_eq!(reader.header_lcid(), reference.header_lcid());
        assert_eq!(reader.entries().len(), reference.entries().len());
        for (actual, expected) in reader.entries().iter().zip(reference.entries()) {
            let data = reference
                .read(expected)
                .unwrap_or_else(|_| panic!("{layer} 参考读取失败"));
            let decoded = reader
                .read(actual)
                .unwrap_or_else(|_| panic!("{layer} 容器读取失败"));
            entries += 1;
            bytes += data.len() as u64;
            differences += usize::from(actual != expected || decoded != data);
        }
    }
    println!(
        "{layer} 样本 {}，条目 {entries}，字节 {bytes}，差异 {differences}",
        paths.len()
    );
    assert!(entries > 0 && bytes > 0);
    assert_eq!(differences, 0);
}

#[test]
fn a_layer_sources_and_chmlib() {
    let fixtures = built_fixtures("chmcmd").unwrap();
    assert!(!fixtures.is_empty());
    let mut paths = Vec::new();
    for fixture in fixtures {
        let expected = fixture.expected().unwrap();
        let reader = open(fixture.chm_path());
        assert!(reader.entries().len() >= expected.entries_min);
        for (path, file) in expected.files {
            let src = fs::read(fixture.source_dir().join(file)).unwrap();
            assert_eq!(reader.read_path(&path).unwrap(), src);
        }
        paths.push(fixture.chm_path().to_owned());
    }
    compare("A", &paths);
}

#[test]
fn b_layer_chmlib() {
    // 清单每个 [[book]] 一条 id，缓存文件名为 <id>.chm。格式变化时显式失败。
    let manifest = include_str!("../../../fixtures/corpus-b.toml");
    let root = corpus("B");
    let mut files = Vec::new();
    let mut missing = Vec::new();
    for book in manifest.split("[[book]]").skip(1) {
        let id = book
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == "id").then_some(value.trim().trim_matches('"'))
            })
            .expect("清单缺少 id");
        let path = root.join(format!("{id}.chm"));
        if path.is_file() {
            files.push(path);
        } else {
            missing.push(id);
        }
    }
    assert!(!files.is_empty() || !missing.is_empty());
    if !missing.is_empty() {
        report(format_args!(
            "SKIPPED B 清单不完整，到齐 {} 本，缺 {} 本，清单 ID {}",
            files.len(),
            missing.len(),
            missing.join(", ")
        ));
    }
    compare("B", &files);
}

#[test]
fn c_layer_chmlib() {
    let mut paths = books("C");
    let bench = benchmark();
    if bench.is_file() {
        if !paths.contains(&bench) {
            paths.push(bench);
        }
        report(format_args!("C 层包含基准书"));
    } else {
        report(format_args!("SKIPPED C 基准书缺失"));
    }
    compare("C", &paths);
}

#[test]
fn lookup_and_ranges() {
    let reader = open(&fixtures_dir().join("chm-built/chmcmd/basic-utf8.chm"));
    assert!(reader.entry("/BEACON.HTM").is_none());
    assert!(matches!(
        reader.read_path("beacon.htm"),
        Err(ChmError::NotFound(_))
    ));
    for (index, entry) in reader.entries().iter().enumerate() {
        assert!(std::ptr::eq(reader.entry(&entry.path).unwrap(), entry));
        let data = reader.read(entry).unwrap();
        assert_eq!(
            reader.read_range(entry, 0..5).unwrap(),
            data[..data.len().min(5)]
        );
        assert_eq!(
            reader.read_range(entry, 3..u64::MAX).unwrap(),
            data[data.len().min(3)..]
        );
        let start = u64::MAX;
        assert!(reader.read_range(entry, start..0).unwrap().is_empty());
        assert_eq!(entry, &reader.entries()[index]);
        let mut forged = entry.clone();
        forged.offset = u64::MAX;
        assert!(matches!(reader.read(&forged), Err(ChmError::NotFound(_))));
    }
}

fn time_pages(reader: &dyn ContainerRead, pages: &[Entry]) -> (Duration, u64, [u8; 32]) {
    let mut hash = Sha256::new();
    let mut bytes = 0;
    let mut elapsed = Duration::ZERO;
    for entry in pages {
        let started = Instant::now();
        let data = reader
            .read(entry)
            .unwrap_or_else(|_| panic!("基准书页面读取失败"));
        elapsed += started.elapsed();
        // 以长度分隔页面。摘要校验在计时之外，只比较实际读取成本。
        let len = data.len() as u64;
        bytes += len;
        hash.update(len.to_le_bytes());
        hash.update(data);
    }
    (elapsed, bytes, hash.finalize().into())
}

#[test]
#[ignore = "需基准书，使用 --release --ignored --nocapture"]
fn benchmark_html() {
    let path = benchmark();
    if !path.is_file() {
        report(format_args!("SKIPPED 基准书缺失"));
        return;
    }
    // ChmlibReader 没有设置缓存的接口。testkit 的 cc 构建支持
    // CFLAGS=-DCHM_MAX_BLOCKS_CACHED=128，对应 v1 设置，未指定时默认为 5。
    let blocks = if option_env!("CFLAGS").is_some_and(|flags| {
        flags
            .split_whitespace()
            .any(|flag| flag == "-DCHM_MAX_BLOCKS_CACHED=128")
    }) {
        128
    } else {
        5
    };
    let mut file = fs::File::open(&path).unwrap();
    std::io::copy(&mut file, &mut std::io::sink()).unwrap();
    let reference = ChmlibReader::open(&path).unwrap();
    let mut pages: Vec<_> = reference
        .entries()
        .iter()
        .filter(|entry| {
            !entry.is_dir()
                && Path::new(&entry.path).extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("htm") || ext.eq_ignore_ascii_case("html")
                })
        })
        .cloned()
        .collect();
    pages.sort_by_key(|entry| {
        (
            match entry.section {
                Section::Uncompressed => 0,
                Section::Compressed => 1,
                Section::Other(n) => n,
            },
            entry.offset,
        )
    }); // 稳定排序，同偏移保留目录的路径顺序。
    let mut rust = Vec::new();
    let mut chmlib = Vec::new();
    let mut bytes = 0;
    for i in 0..7 {
        let ours = || time_pages(&open(&path), &pages);
        let baseline = || time_pages(&ChmlibReader::open(&path).unwrap(), &pages);
        let (a, b) = if i % 2 == 0 {
            (ours(), baseline())
        } else {
            let b = baseline();
            (ours(), b)
        };
        assert!(!pages.is_empty() && a.1 > 0);
        assert!(a.1 == b.1 && a.2 == b.2, "页面长度或内容摘要不一致");
        bytes = a.1;
        rust.push(a.0);
        chmlib.push(b.0);
    }
    rust.sort_unstable();
    chmlib.sort_unstable();
    println!(
        "页面 {}，字节 {bytes}，7 轮 SHA-256 一致，中位数 Rust {:?}，chmlib（{blocks} 块）{:?}",
        pages.len(),
        rust[3],
        chmlib[3]
    );
    if blocks == 128 {
        assert!(rust[3] <= chmlib[3]);
    }
}
