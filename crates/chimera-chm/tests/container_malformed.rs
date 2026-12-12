use std::fs;
use std::sync::Arc;

use chimera_chm::{BytesSource, ChmError, Container, ContainerRead, Limits, Result, Section};
use chimera_testkit::fixtures_dir;

fn sample() -> Vec<u8> {
    fs::read(fixtures_dir().join("chm-built/chmcmd/basic-utf8.chm")).unwrap()
}

fn open(data: &[u8], limits: Limits) -> Result<Container> {
    Container::open(Arc::new(BytesSource::new(data)), limits)
}

fn u64_at(data: &[u8], pos: usize) -> usize {
    u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap()) as usize
}

fn metadata(data: &[u8], suffix: &str) -> usize {
    let reader = open(data, Limits::default()).unwrap();
    let entry = reader
        .entries()
        .iter()
        .find(|e| e.path.ends_with(suffix))
        .unwrap();
    u64_at(data, 0x58) + entry.offset as usize
}

fn find(data: &[u8], bytes: &[u8]) -> usize {
    data.windows(bytes.len()).position(|w| w == bytes).unwrap()
}

fn reject(data: &[u8], at: usize, replacement: &[u8]) {
    let mut data = data.to_vec();
    data[at..at + replacement.len()].copy_from_slice(replacement);
    assert!(
        open(&data, Limits::default()).is_err(),
        "未拒绝偏移 {at:#x} 处的变异"
    );
}

#[test]
fn truncated_files_and_invalid_headers() {
    let data = sample();
    for end in [0, 3, 4, 0x57, 0x5f, 0xc3, 0xd0, 0x1000, data.len() - 1] {
        assert!(open(&data[..end], Limits::default()).is_err());
    }
    let mut invalid = data.clone();
    invalid[0] ^= 1;
    assert!(matches!(
        open(&invalid, Limits::default()),
        Err(ChmError::NotChm)
    ));
    for field in [0x38, 0x40, 0x48, 0x50, 0x58] {
        reject(&data, field, &u64::MAX.to_le_bytes());
    }
    let itsp = u64_at(&data, 0x48);
    for field in [8, 0x60, itsp, itsp + 8, itsp + 16, itsp + 44, itsp + 68] {
        reject(&data, field, &u32::MAX.to_le_bytes());
    }
}

#[test]
fn directory_cycle_bad_free_space_and_encint_overflow() {
    let data = sample();
    let leaf = find(&data, b"PMGL");
    for field in [12, 16] {
        reject(&data, leaf + field, &0u32.to_le_bytes());
    }
    reject(&data, leaf + 4, &4097u32.to_le_bytes());
    reject(&data, leaf + 20, &[0xff; 10]);
    let section = find(&data, b"/index.htm") + 10;
    reject(&data, section + 1, &[0xff; 10]);
    reject(&data, section + 3, &[0xff; 10]);
}

#[test]
fn control_and_reset_table_bounds() {
    let data = sample();
    let control = metadata(&data, "/ControlData");
    let reset = metadata(&data, "/ResetTable");
    for field in [0, 4, 8, 12, 16, 20] {
        reject(&data, control + field, &0u32.to_le_bytes());
    }
    reject(&data, control + 16, &128u32.to_le_bytes());
    reject(&data, control + 12, &u32::MAX.to_le_bytes());
    for field in [0, 4, 8, 12] {
        reject(&data, reset + field, &u32::MAX.to_le_bytes());
    }
    for field in [16, 24, 32, 40, 48] {
        reject(&data, reset + field, &u64::MAX.to_le_bytes());
    }
    reject(&data, reset + 32, &0u64.to_le_bytes());
    reject(&data, reset + 48, &0u64.to_le_bytes());
    reject(&data, reset + 48, &1u64.to_le_bytes());
}

#[test]
fn budgets_are_checked_at_open() {
    let data = sample();
    for i in 0..6 {
        let mut limits = Limits::default();
        match i {
            0 => limits.max_entries = 1,
            1 => limits.max_total_path_bytes = 1,
            2 => limits.max_entry_length = 1,
            3 => limits.max_directory_chunks = 0,
            4 => limits.max_reset_table_entries = 1,
            _ => limits.max_uncompressed_length = 1,
        }
        assert!(
            matches!(open(&data, limits), Err(ChmError::LimitExceeded { .. })),
            "预算 {i}"
        );
    }
}

#[test]
fn other_section_is_enumerated_but_not_read() {
    let mut data = sample();
    let section = find(&data, b"/index.htm") + 10;
    data[section] = 17;
    let reader = open(&data, Limits::default()).unwrap();
    let entry = reader.entry("/index.htm").unwrap();
    assert_eq!(entry.section, Section::Other(17));
    assert!(matches!(reader.read(entry), Err(ChmError::Unsupported(_))));
    assert!(matches!(
        reader.read_range(entry, 0..0),
        Err(ChmError::Unsupported(_))
    ));
}

#[test]
fn bad_lzx_is_detected_on_demand() {
    let mut data = sample();
    let content = metadata(&data, "/Content");
    data[content..content + 8].fill(0);
    let reader = open(&data, Limits::default()).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            reader.read_path("/index.htm"),
            Err(ChmError::Corrupt { .. })
        ));
    }
    assert!(reader.read_path("/#SYSTEM").is_ok());
}

#[test]
fn reset_table_with_or_without_end_marker() {
    let mut data = sample();
    let reset = metadata(&data, "/ResetTable");
    let with_marker = open(&data, Limits::default()).unwrap();
    let expected = with_marker.read_path("/beacon.htm").unwrap();
    let entry = with_marker
        .entries()
        .iter()
        .find(|e| e.path.ends_with("/ResetTable"))
        .unwrap();
    // chmcmd 的单帧样本在帧起点之外还记录了流末尾。
    assert_eq!(entry.length, 56);
    assert_eq!(u64_at(&data, reset + 48), u64_at(&data, reset + 24));
    let mut pos = find(&data, &entry.raw_path) + entry.raw_path.len() + 1;
    while data[pos] & 0x80 != 0 {
        pos += 1;
    }
    assert_eq!(data[pos + 1], 56);
    data[pos + 1] = 48;
    data[reset + 4..reset + 8].copy_from_slice(&1u32.to_le_bytes());
    let without_marker = open(&data, Limits::default()).unwrap();
    assert_eq!(without_marker.read_path("/beacon.htm").unwrap(), expected);
    reject(&data, reset + 4, &2u32.to_le_bytes());
    reject(&data, reset + 40, &1u64.to_le_bytes());
}

#[test]
fn directory_index_cycle_and_bad_child() {
    let mut data = sample();
    let itsp = u64_at(&data, 0x48);
    let index = u64_at(&data, 0x58);
    let mut page = vec![0u8; 4096];
    page[..4].copy_from_slice(b"PMGI");
    page[4..8].copy_from_slice(&4085u32.to_le_bytes());
    page[8..11].copy_from_slice(&[1, b'/', 0]);
    page[4094..].copy_from_slice(&1u16.to_le_bytes());
    data.splice(index..index, page);
    let len = data.len() as u64;
    data[0x68..0x70].copy_from_slice(&len.to_le_bytes());
    for p in [0x50, 0x58] {
        let n = u64_at(&data, p) as u64 + 4096;
        data[p..p + 8].copy_from_slice(&n.to_le_bytes());
    }
    for (p, n) in [(24, 2u32), (28, 1), (44, 2)] {
        data[itsp + p..itsp + p + 4].copy_from_slice(&n.to_le_bytes());
    }
    open(&data, Limits::default()).unwrap();
    reject(&data, index + 10, &[1]);
    reject(&data, index + 10, &[2]);
    reject(&data, index + 10, &[0x80]);
}

#[test]
fn version_two_without_compression_and_lcid_fallback() {
    let mut data = sample();
    let base = u64_at(&data, 0x58);
    data[4..8].copy_from_slice(&2u32.to_le_bytes());
    data[8..12].copy_from_slice(&0x58u32.to_le_bytes());
    data[0x14..0x18].copy_from_slice(&0x804u32.to_le_bytes());
    data[0x58..0x60].fill(0xff);
    let page = base - 4096;
    // 单字节 ENCINT。两个原始名分别按 GBK 和 UTF-8 解码到相同路径。
    let mut rows = Vec::new();
    for (offset, name) in [b"/\xd0\xc7".as_slice(), "/星".as_bytes()]
        .iter()
        .enumerate()
    {
        rows.push(name.len() as u8);
        rows.extend_from_slice(name);
        rows.extend_from_slice(&[0, offset as u8, 1]);
    }
    data[page + 4..page + 8].copy_from_slice(&((4096 - 20 - rows.len()) as u32).to_le_bytes());
    data[page + 20..base].fill(0);
    data[page + 20..page + 20 + rows.len()].copy_from_slice(&rows);
    data[base - 2..base].copy_from_slice(&2u16.to_le_bytes());
    data[base..base + 2].copy_from_slice(b"ab");
    let book = open(&data, Limits::default()).unwrap();
    assert_eq!(book.entries().len(), 2);
    assert_eq!(book.read_path("/星").unwrap(), b"a");
    assert_eq!(book.entries()[1].path, "/星");
    assert_eq!(book.read(&book.entries()[1].clone()).unwrap(), b"b");
    reject(&data, base - 2, &3u16.to_le_bytes());
    reject(&data, page + 4, &4096u32.to_le_bytes());
}

#[test]
fn metadata_length_disagreements() {
    let data = sample();
    let span = metadata(&data, "/SpanInfo");
    reject(&data, span, &(u64_at(&data, span) as u64 + 1).to_le_bytes());
    let reset = metadata(&data, "/ResetTable");
    reject(
        &data,
        reset + 24,
        &(u64_at(&data, reset + 24) as u64 - 1).to_le_bytes(),
    );
    reject(
        &data,
        reset + 16,
        &(u64_at(&data, reset + 16) as u64 + 1).to_le_bytes(),
    );
    let mut data = data;
    data.pop();
    let len = data.len() as u64;
    data[0x68..0x70].copy_from_slice(&len.to_le_bytes());
    assert!(matches!(
        open(&data, Limits::default()),
        Err(ChmError::Corrupt { .. })
    ));
}
