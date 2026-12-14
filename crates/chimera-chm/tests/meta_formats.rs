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
fn alink_listing_resolves_topic_ids_across_blocks() {
    const ALINK: &str = "/$WWAssociativeLinks/BTree";
    let mut tree = vec![0; 76 + 3 * 2048];
    tree[..2].copy_from_slice(b";)");
    tree[4..6].copy_from_slice(&2048u16.to_le_bytes());
    tree[6..9].copy_from_slice(b"X44");
    set(&mut tree, 26, 1); // 两个叶块，第三块为索引块。
    set(&mut tree, 38, 3);
    set(&mut tree, 44, 3);
    set(&mut tree, 56, 1);
    let entry = |keyword: &str, see_also: bool, payload: &[u8]| {
        let mut bytes = Vec::new();
        for unit in keyword.encode_utf16().chain([0]) {
            bytes.extend(unit.to_le_bytes());
        }
        let start = bytes.len();
        bytes.resize(start + 16, 0);
        if see_also {
            bytes[start] = 2;
        }
        set(&mut bytes, start + 12, 1);
        bytes.extend(payload);
        bytes.extend([0; 8]);
        bytes
    };
    let mut block = |index: usize, count: u16, entries: &[u8]| {
        let start = 76 + index * 2048;
        let space = u16::try_from(2048 - 12 - entries.len()).unwrap();
        tree[start..start + 2].copy_from_slice(&space.to_le_bytes());
        tree[start + 2..start + 4].copy_from_slice(&count.to_le_bytes());
        tree[start + 12..start + 12 + entries.len()].copy_from_slice(entries);
    };
    block(
        0,
        2,
        &[
            entry("alias", true, b"x\x00\x00\x00"),
            entry("甲", false, &0u32.to_le_bytes()),
        ]
        .concat(),
    );
    block(1, 1, &entry("乙🎲", false, &1u32.to_le_bytes()));
    let make_chm = |tree| {
        let mut topics = vec![0; 32];
        set(&mut topics, 4, 1);
        set(&mut topics, 20, u32::MAX);
        set(&mut topics, 24, 12);
        let mut urls = vec![0; 24];
        set(&mut urls, 20, 16);
        let mut strings = vec![0; 16];
        strings[8..16].copy_from_slice(b"one.htm\0");
        strings.extend(b"\0\0\0\0\0\0\0\0two.htm#end\0");
        chm([
            (ALINK, Some(tree)),
            ("/#TOPICS", Some(topics)),
            ("/#STRINGS", Some(b"\0One\0".to_vec())),
            ("/#URLTBL", Some(urls)),
            ("/#URLSTR", Some(strings)),
        ])
    };
    let book = make_chm(tree.clone());
    let topics = book
        .alink_topics(&["乙🎲", "甲", "乙🎲"], 100)
        .unwrap()
        .unwrap();
    assert_eq!(topics.len(), 2);
    assert_eq!(topics[0].local, "one.htm");
    assert_eq!(topics[0].title.as_deref(), Some("One"));
    assert_eq!(topics[1].local, "two.htm#end");
    assert!(
        book.alink_topics(&["乙", "alias"], 100)
            .unwrap()
            .unwrap()
            .is_empty()
    );
    assert!(chm([]).alink_topics(&["甲"], 100).unwrap().is_none());
    set(&mut tree, 26, u32::MAX);
    assert!(matches!(
        make_chm(tree).alink_topics(&["甲"], 100),
        Err(ChmError::Corrupt { .. })
    ));
}

#[test]
fn alink_rejects_malformed_leaf_records_and_out_of_range_topic() {
    const ALINK: &str = "/$WWAssociativeLinks/BTree";
    let leaf = |record: &[u8]| {
        let mut tree = vec![0; 76 + 2048];
        tree[..2].copy_from_slice(b";)");
        tree[4..6].copy_from_slice(&2048u16.to_le_bytes());
        tree[6..9].copy_from_slice(b"X44");
        set(&mut tree, 38, 1);
        set(&mut tree, 44, 1);
        set(&mut tree, 56, 1);
        let spare = u16::try_from(2048 - 12 - record.len()).unwrap();
        tree[76..78].copy_from_slice(&spare.to_le_bytes());
        tree[78..80].copy_from_slice(&1u16.to_le_bytes());
        tree[88..88 + record.len()].copy_from_slice(record);
        tree
    };
    let mut topic = vec![b'a', 0, 0, 0];
    topic.extend([0; 28]);
    set(&mut topic, 16, 1); // 一个主题引用。
    set(&mut topic, 20, 1); // #TOPICS 只有序号 0。
    let mut length = topic.clone();
    set(&mut length, 16, 2);
    for (case, record) in [
        ("truncated UTF-16", &b"a"[..]),
        ("missing terminator", &[b'a', 0, b'b', 0]),
        ("unpaired surrogate", &[0, 0xd8, 0, 0]),
        ("record length", &length),
        ("missing footer", &topic[..topic.len() - 1]),
        ("topic out of range", &topic),
    ] {
        let book = chm([(ALINK, Some(leaf(record))), ("/#TOPICS", Some(vec![0; 16]))]);
        assert!(
            matches!(
                book.alink_topics(&["a"], 100),
                Err(ChmError::Corrupt { .. })
            ),
            "{case}"
        );
    }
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
    chm(toc_streams(next, topic_lookup, text_toc))
}

fn toc_streams(
    next: u32,
    topic_lookup: u32,
    text_toc: Option<Vec<u8>>,
) -> BTreeMap<&'static str, Option<Vec<u8>>> {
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
    BTreeMap::from([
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

#[test]
fn corrupt_optional_merge_declarations_keep_system_toc_and_index_readable() {
    let truncated = b"T#SM";
    let mut header = vec![0; 0x54];
    header[..4].copy_from_slice(b"T#SM");
    set(&mut header, 0x48, 1);
    set(&mut header, 0x50, 1);
    let records: &[(u16, &[u8])] = &[
        (0, b"one.hhc"),
        (1, b"one.hhk"),
        (3, b"Title"),
        (4, &0x0804u32.to_le_bytes()),
    ];
    for (idxhdr, inline, expected_merges) in [
        (Some(truncated.to_vec()), None, &[][..]),
        (None, None, &[][..]), // 模拟独立流读取失败。
        (Some(header.clone()), None, &["other.chm"][..]),
        (
            Some(truncated.to_vec()),
            Some(header.as_slice()),
            &["other.chm"][..],
        ),
        (Some(header.clone()), Some(truncated.as_slice()), &[][..]),
    ] {
        let mut records = records.to_vec();
        records.extend(inline.map(|header| (13, header)));
        let chm = chm([
            ("/#SYSTEM", Some(system(&records))),
            ("/#IDXHDR", idxhdr),
            ("/#STRINGS", Some(b"\0other.chm\0".to_vec())),
            (
                "/one.hhc",
                Some(b"<OBJECT><param name=Name value=Chapter></OBJECT>".to_vec()),
            ),
            (
                "/one.hhk",
                Some(b"<OBJECT><param name=Keyword value=Term></OBJECT>".to_vec()),
            ),
        ]);
        let info = chm.system().unwrap();
        assert_eq!(info.title.as_deref(), Some("Title"));
        assert_eq!(info.merged_files, expected_merges);
        assert_eq!(chm.default_encoding().unwrap(), encoding_rs::GB18030);
        assert_eq!(chm.toc().unwrap().items[0].name, "Chapter");
        assert_eq!(chm.index().unwrap().items[0].name, "Term");
    }
}

#[test]
fn decorative_text_toc_falls_back_to_binary_then_topics() {
    let text = b"<UL><LI><OBJECT><param name=ImageNumber value=1><param name=Custom value=decoration></OBJECT></UL>";
    let mut streams = toc_streams(0, 12, Some(text.to_vec()));
    assert_eq!(chm(streams.clone()).toc().unwrap().items[0].name, "Book");
    streams.remove("/#TOCIDX");
    assert_eq!(chm(streams).toc().unwrap().items[0].name, "Topic");
}

#[test]
fn decorative_configured_sitemaps_fall_back_to_the_next_text_files() {
    let empty = b"<UL><LI><OBJECT><param name=ImageNumber value=1></OBJECT></UL>";
    let usable = b"<UL><LI><OBJECT><param name=Name value=Usable></OBJECT></UL>";
    let chm = chm([
        ("/#SYSTEM", Some(system(&[(0, b"a.hhc"), (1, b"a.hhk")]))),
        ("/a.hhc", Some(empty.to_vec())),
        ("/a.hhk", Some(empty.to_vec())),
        ("/b.hhc", Some(usable.to_vec())),
        ("/b.hhk", Some(usable.to_vec())),
    ]);
    assert_eq!(chm.toc().unwrap().items[0].name, "Usable");
    assert_eq!(chm.index().unwrap().items[0].name, "Usable");
}

#[test]
fn index_skips_empty_parents_preserves_children_and_retains_navigation_fields() {
    let text = br#"
        <UL>
        <LI><OBJECT><param name=ImageNumber value=1></OBJECT>
        <UL><LI><OBJECT>
        <param name=Name value="Book\Section\Child"><param name=Name value=Child>
        <param name=Local value=child.htm><param name=Local value=other.htm>
        </OBJECT></UL>
        <LI><OBJECT><param name=Name value=" "><param name=Local value=""></OBJECT>
        <LI><OBJECT><param name=Local value=target.htm></OBJECT>
        <LI><OBJECT><param name=URL value="its:other.chm::/target.htm"></OBJECT>
        <LI><OBJECT><param name=Merge value=other.hhk></OBJECT>
        <LI><OBJECT><param name="See Also" value=Child></OBJECT>
        </UL>
    "#;
    let chm = chm([("/a.hhk", Some(text.to_vec()))]);
    let items = &chm.index().unwrap().items;
    assert_eq!(items.len(), 5);
    assert!(items.iter().all(|item| item.children.is_empty()));
    assert_eq!(items[0].name, "Child");
    assert_eq!(items[0].names, [r"Book\Section\Child", "Child"]);
    assert_eq!(items[0].local.as_deref(), Some("child.htm"));
    assert_eq!(items[0].params, [("Local".into(), "other.htm".into())]);
    assert_eq!(items[1].local.as_deref(), Some("target.htm"));
    assert_eq!(items[2].url.as_deref(), Some("its:other.chm::/target.htm"));
    assert_eq!(items[3].merge.as_deref(), Some("other.hhk"));
    assert_eq!(items[4].see_also.as_deref(), Some("Child"));
}

#[test]
fn binary_toc_rejects_partial_overlap_and_child_cycles_before_topics_fallback() {
    for (case, pointer, value) in [
        ("child inside parent", 4096 + 20, 4096 + 8),
        ("child points to parent start", 4096 + 20, 4096),
        ("child sibling points back to parent", 4096 + 28 + 16, 4096),
    ] {
        let mut streams = toc_streams(0, 12, None);
        set(
            streams.get_mut("/#TOCIDX").unwrap().as_mut().unwrap(),
            pointer,
            value,
        );
        let chm = chm(streams);
        assert!(
            matches!(
                read_binary_toc(chm.container().as_ref()),
                Err(ChmError::Corrupt {
                    what: "/#TOCIDX",
                    ..
                })
            ),
            "{case}"
        );
        let toc = chm.toc().unwrap();
        assert_eq!(toc.items[0].name, "Topic", "{case}");
        assert!(toc.items[0].children.is_empty(), "{case}");
    }
}

#[test]
fn binary_toc_rejects_an_overlap_from_an_earlier_offset_and_a_grandchild_cycle() {
    // 第一条记录跳到第三条，第三条的后继指向位于自己之前 4 字节的位置。
    // 两个范围都完整位于节点区域内，不能仅靠边界或起点判重。
    let earlier_overlap = toc_records(
        &[(0, 0, 4096 + 40, 0), (0, 0, 0, 0), (0, 0, 4096 + 36, 0)],
        0,
    );
    let grandchild_cycle = toc_records(
        &[(4, 0, 0, 4096 + 28), (4, 0, 0, 4096 + 56), (4, 0, 0, 4096)],
        0,
    );
    for toc in [earlier_overlap, grandchild_cycle] {
        let chm = chm([("/#TOCIDX", Some(toc))]);
        assert!(matches!(
            read_binary_toc(chm.container().as_ref()),
            Err(ChmError::Corrupt {
                what: "/#TOCIDX",
                ..
            })
        ));
    }
}

#[test]
fn binary_toc_rejects_truncated_leaf_and_folder_records() {
    for (flags, width) in [(0, 19), (4, 24)] {
        let mut toc = toc_records(&[], 0);
        toc.resize(4096 + width, 0);
        set(&mut toc, 4, (4096 + width) as u32);
        set(&mut toc, 12, (4096 + width) as u32);
        set(&mut toc, 4096 + 4, flags);
        let chm = chm([("/#TOCIDX", Some(toc))]);
        assert!(
            matches!(
                read_binary_toc(chm.container().as_ref()),
                Err(ChmError::Corrupt {
                    what: "/#TOCIDX",
                    ..
                })
            ),
            "flags={flags}, width={width}"
        );
    }
}

// 记录按传入顺序排列。测试直接构造记录及其偏移，以覆盖编译器无法产生的边界。
fn toc_records(records: &[(u32, u32, u32, u32)], local_count: usize) -> Vec<u8> {
    let mut toc = vec![0; 4096];
    for &(flags, reference, next, child) in records {
        let offset = toc.len();
        let width = if flags & 4 == 0 { 20 } else { 28 };
        toc.resize(offset + width, 0);
        set(&mut toc, offset + 4, flags);
        set(&mut toc, offset + 8, reference);
        set(&mut toc, offset + 16, next);
        if flags & 4 != 0 {
            set(&mut toc, offset + 20, child);
        }
    }
    let topics = toc.len();
    let entries = topics + 4 * local_count;
    toc.resize(entries + 16 * local_count, 0);
    set(&mut toc, 0, 4096);
    set(&mut toc, 4, entries as u32);
    set(&mut toc, 8, local_count as u32);
    set(&mut toc, 12, topics as u32);
    toc
}

#[test]
fn binary_toc_preserves_siblings_multilevel_children_and_targets_on_parents() {
    const ROOT: u32 = 4096;
    const FOLDER: u32 = ROOT + 28;
    const GRANDCHILD: u32 = FOLDER + 28;
    const CHILD_SIBLING: u32 = GRANDCHILD + 20;
    const ROOT_SIBLING: u32 = CHILD_SIBLING + 20;
    let mut streams = toc_streams(0, 12, None);
    streams.insert(
        "/#STRINGS",
        Some(b"\0Book\0Topic\0Leaf\0Sibling\0End\0".to_vec()),
    );
    streams.insert(
        "/#TOCIDX",
        Some(toc_records(
            &[
                (12, 0, ROOT_SIBLING, FOLDER),
                (4, 1, CHILD_SIBLING, GRANDCHILD),
                (0, 12, 0, 0),
                (0, 17, 0, 0),
                (0, 25, 0, 0),
            ],
            1,
        )),
    );
    let chm = chm(streams);
    let toc = read_binary_toc(chm.container().as_ref()).unwrap().unwrap();
    assert_eq!(
        toc.iter()
            .map(|node| node.title.as_str())
            .collect::<Vec<_>>(),
        ["Topic", "End"]
    );
    assert_eq!(toc[0].local.as_deref(), Some("topic.htm#part"));
    assert_eq!(
        toc[0]
            .children
            .iter()
            .map(|node| node.title.as_str())
            .collect::<Vec<_>>(),
        ["Book", "Sibling"]
    );
    assert_eq!(toc[0].children[0].children[0].title, "Leaf");
    assert!(toc[1].children.is_empty());
}

#[test]
fn binary_toc_depth_and_node_limits_include_the_boundary() {
    for depth in [128, 129] {
        let chain: Vec<_> = (1..depth)
            .map(|index| (4, 0, 0, 4096 + 28 * index))
            .chain([(0, 0, 0, 0)])
            .collect();
        let chm = chm([("/#TOCIDX", Some(toc_records(&chain, 0)))]);
        let result = read_binary_toc(chm.container().as_ref());
        if depth == 128 {
            let toc = result.unwrap().unwrap();
            let mut level = toc.as_slice();
            for _ in 0..depth {
                assert_eq!(level.len(), 1);
                level = &level[0].children;
            }
            assert!(level.is_empty());
        } else {
            assert!(matches!(
                result,
                Err(ChmError::LimitExceeded {
                    what: "binary TOC depth",
                    limit: 128
                })
            ));
        }
    }

    for count in [100_000, 100_001] {
        let siblings: Vec<_> = (1..count)
            .map(|index| (0, 0, 4096 + 20 * index, 0))
            .chain([(0, 0, 0, 0)])
            .collect();
        let chm = chm([("/#TOCIDX", Some(toc_records(&siblings, 0)))]);
        let result = read_binary_toc(chm.container().as_ref());
        if count == 100_000 {
            assert_eq!(result.unwrap().unwrap().len(), count as usize);
        } else {
            assert!(matches!(
                result,
                Err(ChmError::LimitExceeded {
                    what: "binary TOC nodes",
                    limit: 100_000
                })
            ));
        }
    }
}

#[test]
fn binary_toc_string_limits_include_the_boundary() {
    const STRING_LIMIT: usize = 64 * 1024;
    const DECODE_LIMIT: usize = 32 * 1024 * 1024;
    for length in [STRING_LIMIT, STRING_LIMIT + 1] {
        let mut strings = vec![b'x'; length + 2];
        strings[0] = 0;
        strings[length + 1] = 0;
        let chm = chm([
            ("/#TOCIDX", Some(toc_records(&[(0, 1, 0, 0)], 0))),
            ("/#STRINGS", Some(strings)),
        ]);
        let result = read_binary_toc(chm.container().as_ref());
        if length == STRING_LIMIT {
            assert_eq!(result.unwrap().unwrap()[0].title.len(), STRING_LIMIT);
        } else {
            assert!(
                matches!(result, Err(ChmError::LimitExceeded { what: "metadata string length", limit }) if limit == STRING_LIMIT as u64)
            );
        }
    }

    let full_strings = DECODE_LIMIT / STRING_LIMIT;
    for extra in [false, true] {
        let count = full_strings + usize::from(extra);
        let nodes: Vec<_> = (0..count)
            .map(|i| {
                let next = if i + 1 == count {
                    0
                } else {
                    4096 + 20 * (i + 1) as u32
                };
                // 预算超限的用例只多解码 1 个字节，复用同一个字符串表。
                let reference = if i == full_strings {
                    STRING_LIMIT as u32
                } else {
                    1
                };
                (0, reference, next, 0)
            })
            .collect();
        let mut strings = vec![b'x'; STRING_LIMIT + 2];
        strings[0] = 0;
        strings[STRING_LIMIT + 1] = 0;
        let chm = chm([
            ("/#TOCIDX", Some(toc_records(&nodes, 0))),
            ("/#STRINGS", Some(strings)),
        ]);
        let result = read_binary_toc(chm.container().as_ref());
        if extra {
            assert!(
                matches!(result, Err(ChmError::LimitExceeded { what: "decoded metadata strings", limit }) if limit == DECODE_LIMIT as u64)
            );
        } else {
            let nodes = result.unwrap().unwrap();
            assert_eq!(nodes.len(), full_strings);
            assert_eq!(
                nodes.iter().map(|node| node.title.len()).sum::<usize>(),
                DECODE_LIMIT
            );
        }
    }
}

#[test]
fn topic_url_string_offsets_and_nul_terminators_are_checked() {
    for offset in [Some(u32::MAX), None] {
        let mut streams = toc_streams(0, 12, None);
        if let Some(offset) = offset {
            set(
                streams.get_mut("/#URLTBL").unwrap().as_mut().unwrap(),
                20,
                offset,
            );
        } else {
            streams.get_mut("/#URLSTR").unwrap().as_mut().unwrap().pop();
        }
        let chm = chm(streams);
        assert!(matches!(
            read_topics(chm.container().as_ref()),
            Err(ChmError::Corrupt {
                what: "/#URLSTR",
                ..
            })
        ));
    }
}

#[test]
fn windows_rejects_a_truncated_last_row() {
    let mut windows = vec![0; 8 + 2 * 0xc4 - 1];
    set(&mut windows, 0, 2);
    set(&mut windows, 4, 0xc4);
    let chm = chm([("/#WINDOWS", Some(windows))]);
    assert!(matches!(
        read_windows(chm.container().as_ref()),
        Err(ChmError::Corrupt {
            what: "/#WINDOWS",
            ..
        })
    ));
}

#[test]
fn flat_topics_toc_caps_output_at_one_hundred_thousand_targets() {
    for count in [100_000, 100_001] {
        let mut topics = vec![0; 16 * (count + 1)];
        // 第一条没有目标，不占输出预算。最后一条可用于验证保留的是前 10 万个目标。
        for index in 1..count {
            set(&mut topics, 16 * index + 8, 12);
        }
        set(&mut topics, 16 * count + 8, 24);
        let mut urltbl = vec![0; 36];
        set(&mut urltbl, 20, 9);
        set(&mut urltbl, 32, 22);
        let mut urlstr = vec![0; 9];
        urlstr.extend(b"\0\0\0\0\0\0\0\0page\0");
        urlstr.extend(b"\0\0\0\0\0\0\0\0last\0");
        let chm = chm([
            ("/#TOPICS", Some(topics)),
            ("/#URLTBL", Some(urltbl)),
            ("/#URLSTR", Some(urlstr)),
        ]);
        let toc = chm.toc().unwrap();
        assert_eq!(toc.items.len(), 100_000);
        let last = if count == 100_000 { "last" } else { "page" };
        assert_eq!(toc.items.last().unwrap().local.as_deref(), Some(last));
        assert_eq!(
            read_topics(chm.container().as_ref()).unwrap().len(),
            count + 1
        );
    }
}
