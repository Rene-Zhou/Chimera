use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use chimera_chm::meta::{read_binary_toc, read_topics, read_windows};
use chimera_chm::{Chm, ChmError, ContainerRead, Entry, Result, Section};
use chimera_testkit::ChmlibReader;
use chimera_testkit::fixtures_dir;

// Add synthetic metadata streams to a reference reader without putting altered CHMs on disk.
struct Streams {
    reference: ChmlibReader,
    entries: Vec<Entry>,
    streams: BTreeMap<&'static str, Option<Vec<u8>>>,
}

impl ContainerRead for Streams {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries
            .binary_search_by_key(&path, |entry| entry.path.as_str())
            .ok()
            .map(|index| &self.entries[index])
    }

    fn header_lcid(&self) -> u32 {
        self.reference.header_lcid()
    }

    fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        self.read_range(entry, 0..entry.length)
    }

    fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>> {
        match self.streams.get(entry.path.as_str()) {
            Some(Some(bytes)) => {
                let end = range.end.min(entry.length);
                let start = range.start.min(end) as usize;
                let end = end as usize;
                Ok(bytes[start..end].to_vec())
            }
            Some(None) => Err(ChmError::Corrupt {
                what: "test read",
                offset: None,
            }),
            None => self.reference.read_range(entry, range),
        }
    }
}

fn chm(streams: impl IntoIterator<Item = (&'static str, Option<Vec<u8>>)>) -> Chm {
    let reference = ChmlibReader::open(fixtures_dir().join("chm-built/chmcmd/no-hhc.chm")).unwrap();
    let streams: BTreeMap<_, _> = streams.into_iter().collect();
    let entries = streams
        .iter()
        .map(|(&path, data)| Entry {
            path: path.into(),
            raw_path: path.as_bytes().into(),
            section: Section::Uncompressed,
            offset: 0,
            length: data.as_ref().map_or(1, |bytes| bytes.len() as u64),
        })
        .collect();
    Chm::from_container(Arc::new(Streams {
        reference,
        entries,
        streams,
    }))
}

fn system(records: &[(u16, &[u8])]) -> Vec<u8> {
    let mut bytes = 3u32.to_le_bytes().to_vec();
    for (code, payload) in records {
        bytes.extend(code.to_le_bytes());
        bytes.extend(u16::try_from(payload.len()).unwrap().to_le_bytes());
        bytes.extend(*payload);
    }
    bytes
}

fn set(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn system_reads_lcid_after_strings_and_distinguishes_title_from_toc() {
    let mut merge_header = vec![0; 0x54];
    merge_header[..4].copy_from_slice(b"T#SM");
    set(&mut merge_header, 0x48, 1);
    set(&mut merge_header, 0x50, 1);
    let chm = chm([
        (
            "/#SYSTEM",
            Some(system(&[
                (0, b"contents.hhc\0"),
                (1, b"keywords.hhk\0"),
                (2, "目录.htm".as_bytes()),
                (3, b"\xb2\xe2\xca\xd4\0"),
                (5, b"main\0"),
                (9, b"compiler\0"),
                (13, &merge_header),
                (16, b"Arial,10,134\0"),
                (4, &0x0804u32.to_le_bytes()),
            ])),
        ),
        ("/#STRINGS", Some(b"\0other.chm\0".to_vec())),
        ("/#TOCIDX", Some(vec![0; 4096])),
        ("/$WWKeywordLinks/BTree", Some(vec![1])),
        ("/$FIftiMain", Some(vec![1])),
    ]);
    let info = chm.system().unwrap();
    assert_eq!(info.version, 3);
    assert_eq!(info.lcid, Some(0x0804));
    assert_eq!(info.title.as_deref(), Some("测试"));
    assert_eq!(info.default_topic.as_deref(), Some("/目录.htm"));
    assert_eq!(info.toc_file.as_deref(), Some("/contents.hhc"));
    assert_eq!(info.index_file.as_deref(), Some("/keywords.hhk"));
    assert_eq!(info.default_window.as_deref(), Some("main"));
    assert_eq!(info.default_font.as_deref(), Some("Arial,10,134"));
    assert_eq!(info.compiler.as_deref(), Some("compiler"));
    assert_eq!(info.merged_files, ["other.chm"]);
    assert!(info.has_binary_toc && info.has_binary_index && info.has_full_text_search);
    assert!(std::ptr::eq(info, chm.system().unwrap()));
    assert_eq!(chm.default_encoding().unwrap(), encoding_rs::GB18030);
}

#[test]
fn system_rejects_truncation_and_missing_system_uses_header_lcid() {
    for bytes in [
        vec![1],
        vec![3, 0, 0, 0, 2, 0, 5, 0, b'x'],
        system(&[(4, b"xx")]),
    ] {
        let chm = chm([("/#SYSTEM", Some(bytes))]);
        assert!(matches!(chm.system(), Err(ChmError::Corrupt { .. })));
        assert!(chm.toc().is_err());
        assert!(chm.index().is_err());
    }
    let chm = chm([]);
    assert_eq!(chm.system().unwrap().lcid, None);
    assert_eq!(chm.default_encoding().unwrap(), encoding_rs::WINDOWS_1252);
    assert!(chm.toc().unwrap().items.is_empty());
}

#[test]
fn system_paths_use_lcid_after_trying_utf8() {
    let chm = chm([(
        "/#SYSTEM",
        Some(system(&[
            (2, b"chapters\\\xcd\xe6\xbc\xd2.htm"),
            (4, &0x0804u32.to_le_bytes()),
        ])),
    )]);
    assert_eq!(
        chm.system().unwrap().default_topic.as_deref(),
        Some("/chapters/玩家.htm")
    );
}

#[test]
fn reads_window_fields_and_uses_the_named_default_window() {
    let mut strings = vec![0];
    let mut windows = vec![0; 8 + 2 * 0xc4];
    set(&mut windows, 0, 2);
    set(&mut windows, 4, 0xc4);
    for (record, fields) in [
        [(8, "other"), (0x60, "a.hhc")].as_slice(),
        &[
            (8, "main"),
            (0x14, "Caption"),
            (0x60, "z.hhc"),
            (0x64, "z.hhk"),
            (0x68, "start.htm"),
            (0x6c, "home.htm"),
        ],
    ]
    .into_iter()
    .enumerate()
    {
        for &(field, value) in fields {
            set(
                &mut windows,
                8 + record * 0xc4 + field,
                strings.len() as u32,
            );
            strings.extend(value.as_bytes());
            strings.push(0);
        }
    }
    let chm = chm([
        ("/#SYSTEM", Some(system(&[(0, b"missing.hhc"), (5, b"MAIN")]))),
        ("/#WINDOWS", Some(windows)),
        ("/#STRINGS", Some(strings)),
        ("/a.hhc", Some(b"<OBJECT><param name=Name value=Other></OBJECT>".to_vec())),
        ("/z.hhc", Some(b"<OBJECT><param name=Name value=Selected></OBJECT>".to_vec())),
        ("/z.hhk", Some(b"<OBJECT><param name=Name value=Index></OBJECT><UL><OBJECT><param name=Name value=Child></OBJECT></UL>".to_vec())),
    ]);
    let windows = read_windows(chm.container().as_ref()).unwrap();
    let main = &windows[1];
    assert_eq!(main.name, "main");
    assert_eq!(main.caption.as_deref(), Some("Caption"));
    assert_eq!(main.toc_file.as_deref(), Some("z.hhc"));
    assert_eq!(main.index_file.as_deref(), Some("z.hhk"));
    assert_eq!(main.default_file.as_deref(), Some("start.htm"));
    assert_eq!(main.home_file.as_deref(), Some("home.htm"));
    let toc = chm.toc().unwrap();
    assert_eq!(toc.items[0].name, "Selected");
    assert!(std::ptr::eq(toc, chm.toc().unwrap()));
    let index = chm.index().unwrap();
    assert_eq!(
        index
            .items
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["Index", "Child"]
    );
    assert!(std::ptr::eq(index, chm.index().unwrap()));
}

fn toc_tables(next: u32, topic_lookup: u32, text_toc: Option<Vec<u8>>) -> Chm {
    let mut topics = vec![0; 16];
    set(&mut topics, 4, 6);
    set(&mut topics, 8, topic_lookup);
    let mut urltbl = vec![0; 24];
    set(&mut urltbl, 20, 1);
    let mut urlstr = vec![0; 9];
    urlstr.extend(b"topic.htm#part\0");
    let topics_start = 4096 + 28 + 20;
    let entries_start = topics_start + 4;
    let mut toc = vec![0; entries_start + 16];
    set(&mut toc, 0, 4096);
    set(&mut toc, 4, entries_start as u32);
    set(&mut toc, 8, 1);
    set(&mut toc, 12, topics_start as u32);
    set(&mut toc, 4096 + 4, 4);
    set(&mut toc, 4096 + 8, 1);
    set(&mut toc, 4096 + 16, next);
    set(&mut toc, 4096 + 20, 4096 + 28);
    set(&mut toc, 4096 + 28 + 4, 8);
    chm([
        ("/#TOPICS", Some(topics)),
        ("/#STRINGS", Some(b"\0Book\0Topic\0".to_vec())),
        ("/#URLTBL", Some(urltbl)),
        ("/#URLSTR", Some(urlstr)),
        ("/#TOCIDX", Some(toc)),
        ("/#SYSTEM", Some(system(&[(0, b"A.HHC")]))),
        ("/a.hhc", text_toc),
    ])
}

#[test]
fn binary_toc_preserves_folders_and_looks_up_topic_and_fragment() {
    let chm = toc_tables(0, 12, None);
    let topics = read_topics(chm.container().as_ref()).unwrap();
    assert_eq!(topics[0].index, 0);
    assert_eq!(topics[0].title.as_deref(), Some("Topic"));
    assert_eq!(topics[0].local, "topic.htm#part");

    let toc = read_binary_toc(chm.container().as_ref()).unwrap().unwrap();
    assert_eq!(toc.len(), 1);
    assert_eq!(toc[0].title, "Book");
    assert_eq!(toc[0].local, None);
    assert_eq!(toc[0].children[0].local.as_deref(), Some("topic.htm#part"));
    assert_eq!(chm.toc().unwrap().items[0].children[0].name, "Topic");
}

#[test]
fn readable_text_toc_has_priority_over_binary_toc() {
    let text =
        b"<OBJECT><param name=Name value=Text><param name=Local value=raw.htm#part></OBJECT>";
    let chm = toc_tables(0, 12, Some(text.to_vec()));
    let item = &chm.toc().unwrap().items[0];
    assert_eq!(item.name, "Text");
    assert_eq!(item.local.as_deref(), Some("raw.htm#part"));
}

#[test]
fn binary_toc_cycles_fall_back_and_invalid_table_offsets_return_errors() {
    let cycle = toc_tables(4096, 12, Some(Vec::new()));
    assert!(matches!(
        read_binary_toc(cycle.container().as_ref()),
        Err(ChmError::Corrupt { .. })
    ));
    assert_eq!(cycle.toc().unwrap().items[0].name, "Topic");
    let invalid = toc_tables(0, u32::MAX, None);
    assert!(matches!(
        read_topics(invalid.container().as_ref()),
        Err(ChmError::Corrupt { .. })
    ));
    assert!(invalid.toc().unwrap().items.is_empty());

    let mut windows = vec![0; 8];
    set(&mut windows, 0, u32::MAX);
    set(&mut windows, 4, 0xc4);
    let invalid = chm([("/#WINDOWS", Some(windows))]);
    assert!(matches!(
        read_windows(invalid.container().as_ref()),
        Err(ChmError::LimitExceeded { .. })
    ));
}
