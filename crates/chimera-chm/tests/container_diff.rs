//! 只将受信任的原始样本交给 chmlib。真实书的断言、输出均不包含路径和内容。
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chimera_chm::{ChmError, Container, ContainerRead, FileSource, Limits};
use chimera_testkit::{ChmlibReader, built_fixtures, fixtures_dir};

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
        eprintln!("{layer} 无样本，跳过");
        return;
    }
    let (mut entries, mut bytes, mut differences) = (0, 0u64, 0);
    for path in paths {
        let reference = ChmlibReader::open(path).unwrap();
        let reader = open(path);
        assert_eq!(reader.header_lcid(), reference.header_lcid());
        assert_eq!(reader.entries().len(), reference.entries().len());
        for (actual, expected) in reader.entries().iter().zip(reference.entries()) {
            let data = reference.read(expected).unwrap();
            let decoded = reader.read(actual).unwrap();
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
    compare("B", &books("B"));
}

#[test]
fn c_layer_chmlib() {
    let mut paths = books("C");
    let bench = benchmark();
    if bench.is_file() && !paths.contains(&bench) {
        paths.push(bench);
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

fn time_pages(reader: &dyn ContainerRead) -> (usize, usize, Duration) {
    let pages: Vec<_> = reader
        .entries()
        .iter()
        .filter(|entry| {
            Path::new(&entry.path).extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("htm") || ext.eq_ignore_ascii_case("html")
            })
        })
        .collect();
    let started = Instant::now();
    let bytes: usize = pages
        .iter()
        .map(|entry| std::hint::black_box(reader.read(entry).unwrap()).len())
        .sum();
    (pages.len(), bytes, started.elapsed())
}

#[test]
#[ignore = "需基准书，使用 --release --ignored --nocapture"]
fn benchmark_html() {
    let path = benchmark();
    if !path.is_file() {
        eprintln!("未找到基准书，跳过");
        return;
    }
    let mut rust = Vec::new();
    let mut chmlib = Vec::new();
    for i in 0..5 {
        let ours = || time_pages(&open(&path));
        let baseline = || time_pages(&ChmlibReader::open(&path).unwrap());
        let (a, b) = if i % 2 == 0 {
            (ours(), baseline())
        } else {
            let b = baseline();
            (ours(), b)
        };
        assert_eq!((a.0, a.1), (b.0, b.1));
        assert!(a.0 > 0 && a.1 > 0);
        println!(
            "页面 {}，字节 {}，Rust {:?}，chmlib {:?}",
            a.0, a.1, a.2, b.2
        );
        rust.push(a.2);
        chmlib.push(b.2);
    }
    rust.sort_unstable();
    chmlib.sort_unstable();
    println!("中位数 Rust {:?}，chmlib {:?}", rust[2], chmlib[2]);
    assert!(rust[2] <= chmlib[2]);
}
