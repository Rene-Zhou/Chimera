use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use chimera_chm::ContainerRead;
use chimera_testkit::{ChmlibReader, Fixture, built_fixtures, fixtures_dir};

const CASES: &[&str] = &[
    "activex",
    "anchors",
    "basic-utf8",
    "cross-book-a",
    "cross-book-b",
    "enc-big5",
    "enc-gbk",
    "no-hhc",
    "p3-search",
    "path-tolerance",
];

#[test]
fn a_layer_files_match_source() -> anyhow::Result<()> {
    let fixtures = built_fixtures("chmcmd")?;
    assert_eq!(
        fixtures.iter().map(Fixture::case).collect::<Vec<_>>(),
        CASES
    );

    for fixture in fixtures {
        let reader = ChmlibReader::open(fixture.chm_path())?;
        let expected = fixture.expected()?;
        let entries = reader.entries();
        println!("{}: {}", fixture.case(), entries.len());
        assert!(entries.len() >= expected.entries_min, "{}", fixture.case());
        assert!(!expected.files.is_empty(), "{}", fixture.case());
        if fixture.case() == "no-hhc" {
            assert!(reader.entry("/#TOPICS").is_some());
            assert!(entries.iter().all(|entry| !entry.path.ends_with(".hhc")));
        }
        for (path, source) in expected.files {
            let bytes = fs::read(fixture.source_dir().join(source))?;
            assert_eq!(reader.read_path(&path)?, bytes, "{} {path}", fixture.case());
        }
    }
    Ok(())
}

#[test]
fn lookup_and_range_follow_container_contract() -> anyhow::Result<()> {
    let path = fixtures_dir().join("chm-built/chmcmd/basic-utf8.chm");
    let reader = ChmlibReader::open(path)?;
    assert!(reader.entry("/BEACON.HTM").is_none());
    assert!(
        reader
            .entries()
            .windows(2)
            .all(|pair| (&pair[0].path, &pair[0].raw_path) <= (&pair[1].path, &pair[1].raw_path))
    );
    let entry = reader.entry("/beacon.htm").unwrap();
    let full = reader.read(entry)?;
    assert_eq!(reader.read_range(entry, 2..8)?, full[2..8]);
    assert_eq!(reader.read_range(entry, 8..u64::MAX)?, full[8..]);
    assert!(reader.read_range(entry, u64::MAX..u64::MAX)?.is_empty());
    let (start, end) = (8, 2);
    assert!(reader.read_range(entry, start..end)?.is_empty());
    Ok(())
}

#[test]
fn c_layer_smoke() {
    let root = std::env::var_os("CHIMERA_CORPUS_C")
        .map_or_else(|| fixtures_dir().join("corpus-c"), PathBuf::from);
    let children = match fs::read_dir(root) {
        Ok(children) => children,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(_) => panic!("无法枚举 C 层目录"),
    };

    let mut books = Vec::new();
    for child in children {
        let child = child.unwrap_or_else(|_| panic!("无法读取 C 层目录项"));
        let path = child.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
        {
            books.push(path);
        }
    }
    books.sort_unstable();

    for (index, path) in books.iter().enumerate() {
        let ordinal = index + 1;
        let started = Instant::now();
        let reader =
            ChmlibReader::open(path).unwrap_or_else(|_| panic!("C 层样本 {ordinal} 无法打开"));
        let mut pages = 0;
        let entries = reader.entries();
        for entry in entries {
            if entry.is_dir() {
                continue;
            }
            let extension = Path::new(&entry.path).extension();
            if extension.is_some_and(|ext: &OsStr| {
                ext.eq_ignore_ascii_case("htm") || ext.eq_ignore_ascii_case("html")
            }) {
                pages += 1;
                assert!(
                    reader.read(entry).is_ok(),
                    "C 层样本 {ordinal} 的第 {pages} 个 HTML 条目读取失败"
                );
            }
        }
        println!(
            "{ordinal}\t{}\t{pages}\t{}",
            entries.len(),
            started.elapsed().as_millis()
        );
    }
}

#[test]
#[ignore = "需要先重新编译样本，并设置 CHIMERA_REBUILT_FIXTURES"]
fn chmcmd_rebuild_matches() -> anyhow::Result<()> {
    use anyhow::Context;
    let output = PathBuf::from(
        std::env::var_os("CHIMERA_REBUILT_FIXTURES").context("缺少 CHIMERA_REBUILT_FIXTURES")?,
    );
    let fixtures = built_fixtures("chmcmd")?;
    let mut rebuilt_paths = fs::read_dir(&output)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    rebuilt_paths.sort_unstable();
    assert_eq!(
        rebuilt_paths,
        fixtures
            .iter()
            .map(|fixture| output.join(fixture.chm_path().file_name().unwrap()))
            .collect::<Vec<_>>()
    );
    for (fixture, rebuilt_path) in fixtures.iter().zip(rebuilt_paths) {
        let committed = ChmlibReader::open(fixture.chm_path())?;
        let rebuilt = ChmlibReader::open(rebuilt_path)?;
        assert_eq!(
            committed.header_lcid(),
            rebuilt.header_lcid(),
            "{}",
            fixture.case()
        );
        let directory = |reader: &ChmlibReader| {
            reader
                .entries()
                .iter()
                .map(|entry| (entry.raw_path.clone(), entry.section))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            directory(&committed),
            directory(&rebuilt),
            "{}",
            fixture.case()
        );
        for (old, new) in committed.entries().iter().zip(rebuilt.entries()) {
            if old.path == "/::DataSpace/Storage/MSCompressed/Content" {
                // 此条目是压缩流本身，其解压后的逻辑条目已逐一比对。
                continue;
            }
            let logical_bytes = |reader: &ChmlibReader, entry: &chimera_chm::Entry| {
                let mut bytes = reader.read(entry)?;
                match entry.path.as_str() {
                    "/#SYSTEM" => {
                        // FPC 3.2.2 的 WriteSYSTEM 在版本号后先写四字节时间戳。
                        assert_eq!(bytes.get(..8), Some([3, 0, 0, 0, 10, 0, 4, 0].as_slice()));
                        bytes[8..12].fill(0);
                    }
                    "/$WWKeywordLinks/Map" => {
                        // AppendBinaryIndexFromSiteMap 跳过开头两字节，未初始化。
                        bytes[..2].fill(0);
                    }
                    name if name.starts_with("/::DataSpace/Storage/MSCompressed/")
                        && name.ends_with("/ResetTable") =>
                    {
                        // 压缩流长度及块偏移会随压缩字节变化，保留其余字段。
                        bytes[0x18..0x20].fill(0);
                        bytes[0x28..].fill(0);
                    }
                    _ => {}
                }
                Ok::<_, chimera_chm::ChmError>(bytes)
            };
            assert!(
                logical_bytes(&committed, old)? == logical_bytes(&rebuilt, new)?,
                "{}：{} 的内容不同",
                fixture.case(),
                old.path
            );
        }
        println!("{}: {} entries", fixture.case(), committed.entries().len());
    }
    Ok(())
}
