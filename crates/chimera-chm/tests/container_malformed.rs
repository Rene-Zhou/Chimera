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
    let expected = fs::read(fixtures_dir().join("chm-src/basic-utf8/beacon.htm")).unwrap();
    assert_eq!(with_marker.read_path("/beacon.htm").unwrap(), expected);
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

#[test]
fn path_budget_charges_both_representations_including_added_slashes() {
    let data = sample();
    let book = open(&data, Limits::default()).unwrap();
    let mut limits = Limits::default();
    limits.max_total_path_bytes = book
        .entries()
        .iter()
        .map(|e| (e.raw_path.len() + e.path.len()) as u64)
        .sum();
    open(&data, limits.clone()).unwrap();
    limits.max_total_path_bytes -= 1;
    assert!(matches!(
        open(&data, limits),
        Err(ChmError::LimitExceeded { .. })
    ));
}

fn append_pages(data: &mut Vec<u8>, pages: Vec<[u8; 4096]>) {
    let base = u64_at(data, 0x58);
    let itsp = u64_at(data, 0x48);
    let count = pages.len();
    data.splice(base..base, pages.into_iter().flatten());
    let len = data.len() as u64;
    data[0x68..0x70].copy_from_slice(&len.to_le_bytes());
    for pos in [0x50, 0x58] {
        let value = (u64_at(data, pos) + count * 4096) as u64;
        data[pos..pos + 8].copy_from_slice(&value.to_le_bytes());
    }
    data[itsp + 44..itsp + 48].copy_from_slice(&(count as u32 + 1).to_le_bytes());
}

fn leaf(prev: u32, next: u32) -> [u8; 4096] {
    let mut page = [0; 4096];
    page[..4].copy_from_slice(b"PMGL");
    page[4..8].copy_from_slice(&4071u32.to_le_bytes());
    page[12..16].copy_from_slice(&prev.to_le_bytes());
    page[16..20].copy_from_slice(&next.to_le_bytes());
    page[20..25].copy_from_slice(&[1, b'x', 0, 0, 1]);
    page[4094..].copy_from_slice(&1u16.to_le_bytes());
    page
}

#[test]
fn predecessor_is_validated_and_charged_but_not_enumerated() {
    let mut data = sample();
    let before = open(&data, Limits::default()).unwrap();
    let pred = u64_at(&data, 0x58);
    let head = pred - 4096;
    data[head + 12..head + 16].copy_from_slice(&1u32.to_le_bytes());
    append_pages(&mut data, vec![leaf(u32::MAX, 0)]);
    let book = open(&data, Limits::default()).unwrap();
    assert_eq!(book.entries(), before.entries());
    let mut limits = Limits::default();
    limits.max_entries = book.entries().len() as u64;
    assert!(matches!(
        open(&data, limits),
        Err(ChmError::LimitExceeded { .. })
    ));
    let mut limits = Limits::default();
    limits.max_total_path_bytes = book
        .entries()
        .iter()
        .map(|e| (e.raw_path.len() + e.path.len()) as u64)
        .sum::<u64>()
        + 2;
    assert!(matches!(
        open(&data, limits),
        Err(ChmError::LimitExceeded { .. })
    ));
    reject(&data, pred + 4, &4096u32.to_le_bytes());
    reject(&data, pred + 4094, &0u16.to_le_bytes());
    reject(&data, pred + 20, &[7]);
    data[pred + 4..pred + 8].copy_from_slice(&4075u32.to_le_bytes());
    reject(&data, pred + 20, &[0x80]);
}

#[test]
fn quickrefs_check_stride_boundaries_and_space_in_both_page_types() {
    let mut data = sample();
    let itsp = u64_at(&data, 0x48);
    let base = u64_at(&data, 0x58);
    reject(&data, itsp + 20, &u32::MAX.to_le_bytes());
    reject(&data, base - 4, &u16::MAX.to_le_bytes());
    reject(&data, base - 4, &1u16.to_le_bytes());
    reject(&data, base - 4, &5u16.to_le_bytes()); // 是边界，但不是该组的起点。
    // 6 个叶块，索引的第 6 条记录在 PMGI 数据区的偏移 15。
    let mut pages: Vec<_> = (1..=5)
        .map(|i| leaf(i - 1, if i == 5 { u32::MAX } else { i + 1 }))
        .collect();
    let mut index = [0; 4096];
    index[..4].copy_from_slice(b"PMGI");
    index[4..8].copy_from_slice(&4070u32.to_le_bytes());
    for i in 0..6 {
        index[8 + 3 * i..11 + 3 * i].copy_from_slice(&[1, b'/', i as u8]);
    }
    index[4092..4094].copy_from_slice(&15u16.to_le_bytes());
    index[4094..].copy_from_slice(&6u16.to_le_bytes());
    pages.push(index);
    data[base - 4096 + 16..base - 4096 + 20].copy_from_slice(&1u32.to_le_bytes());
    append_pages(&mut data, pages);
    for (off, value) in [(24, 2u32), (28, 6), (36, 5)] {
        data[itsp + off..itsp + off + 4].copy_from_slice(&value.to_le_bytes());
    }
    open(&data, Limits::default()).unwrap();
    let pos = base + 5 * 4096;
    reject(&data, pos + 4092, &u16::MAX.to_le_bytes());
    reject(&data, pos + 4092, &14u16.to_le_bytes());
    reject(&data, pos + 4, &2u32.to_le_bytes());
}

#[test]
fn compressed_content_cannot_hide_an_extra_word_behind_updated_lengths() {
    let mut data = sample();
    let table = metadata(&data, "/ResetTable");
    let content = metadata(&data, "/Content");
    let length = u64_at(&data, table + 24);
    assert_eq!(content + length, data.len());
    let name = b"::DataSpace/Storage/MSCompressed/Content";
    let mut pos = find(&data, name) + name.len() + 1;
    while data[pos] & 0x80 != 0 {
        pos += 1;
    }
    pos += 1;
    assert_eq!(
        data[pos..pos + 2],
        [0x80 | (length >> 7) as u8, (length & 127) as u8]
    );
    data[pos + 1] += 2;
    for offset in [24, 48] {
        data[table + offset..table + offset + 8]
            .copy_from_slice(&(length as u64 + 2).to_le_bytes());
    }
    data.extend_from_slice(&[0, 0]);
    let file_len = data.len() as u64;
    data[0x68..0x70].copy_from_slice(&file_len.to_le_bytes());
    let book = open(&data, Limits::default()).unwrap();
    assert!(matches!(
        book.read_path("/index.htm"),
        Err(ChmError::Corrupt { .. })
    ));
}

#[test]
fn one_based_quickrefs_include_the_last_record_of_an_exact_group() {
    let mut data = sample();
    let end = u64_at(&data, 0x58);
    let page = &mut data[end - 4096..end];
    page[20..].fill(0);
    page[4..8].copy_from_slice(&4026u32.to_le_bytes());
    for row in page[20..70].as_chunks_mut::<5>().0 {
        row.copy_from_slice(&[1, b'x', 0, 0, 1]);
    }
    page[4090..4092].copy_from_slice(&45u16.to_le_bytes());
    page[4092..4094].copy_from_slice(&20u16.to_le_bytes());
    page[4094..].copy_from_slice(&10u16.to_le_bytes());
    open(&data, Limits::default()).unwrap();
    reject(&data, end - 6, &u16::MAX.to_le_bytes());
    // 换成 0 起算时只有一项，余下的两个字节只是自由空间。
    data[end - 4..end - 2].copy_from_slice(&25u16.to_le_bytes());
    data[end - 6..end - 4].fill(0xff);
    open(&data, Limits::default()).unwrap();
}

#[test]
fn compressed_tail_verification_is_charged_to_the_read() {
    let data = sample();
    let mut limits = Limits::default();
    // 单帧压缩流，主解码和末字复核各 32 KiB。
    limits.max_extra_decode_bytes = 65534;
    let book = open(&data, limits.clone()).unwrap();
    let entry = book.entry("/index.htm").unwrap();
    assert!(matches!(
        book.read_range(entry, 0..1),
        Err(ChmError::LimitExceeded { .. })
    ));
    limits.max_extra_decode_bytes += 1;
    let book = open(&data, limits).unwrap();
    let expected = fs::read(fixtures_dir().join("chm-src/basic-utf8/index.htm")).unwrap();
    assert_eq!(book.read_range(entry, 0..1).unwrap(), expected[..1]);
}
