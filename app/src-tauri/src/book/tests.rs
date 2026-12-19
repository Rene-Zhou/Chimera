use std::collections::BTreeMap;
use std::ops::Range;

use chimera_chm::{ContainerRead, Section};
use tauri::http::{Request, StatusCode};

use super::*;
use crate::protocol::Sessions;

struct Streams {
    entries: Vec<Entry>,
    data: Vec<Vec<u8>>,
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
        0x0409
    }

    fn read(&self, entry: &Entry) -> chimera_chm::Result<Vec<u8>> {
        self.read_range(entry, 0..entry.length)
    }

    fn read_range(&self, entry: &Entry, range: Range<u64>) -> chimera_chm::Result<Vec<u8>> {
        let end = range.end.min(entry.length);
        let start = range.start.min(end);
        Ok(self.data[entry.offset as usize][start as usize..end as usize].to_vec())
    }
}

fn book_with_streams(streams: BTreeMap<&str, Vec<u8>>) -> Book {
    let mut container = Streams {
        entries: Vec::new(),
        data: Vec::new(),
    };
    for (path, bytes) in streams {
        container.entries.push(Entry {
            path: path.into(),
            raw_path: path.as_bytes().into(),
            section: Section::Uncompressed,
            offset: container.data.len() as u64,
            length: bytes.len() as u64,
        });
        container.data.push(bytes);
    }
    let mut book = Book::open(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/chm-built/chmcmd/basic-utf8.chm"),
    )
    .unwrap();
    book.paths = Arc::new(PathIndex::build(&container));
    book.chm = Chm::from_container(Arc::new(container));
    book
}

#[test]
fn alink_counts_only_distinct_openable_pages_towards_the_limit() {
    let paths = std::iter::repeat_n("missing.htm".to_owned(), 105)
        .chain([
            "_cHiMeRa/hidden.htm".into(),
            "asset.png".into(),
            format!("index.htm#{}", "x".repeat(1025)),
            "ms-its:other.chm::/index.htm".into(),
            "index.htm#part0".into(), // 大小写不同的路径仍指向同一页。
        ])
        .chain((0..101).map(|i| format!("INDEX.HTM#part{i}")))
        .collect::<Vec<_>>();

    let mut topics = Vec::new();
    let mut urls = Vec::new();
    let mut strings = Vec::new();
    let mut record = vec![b'a', 0, 0, 0];
    record.extend([0; 12]);
    record.extend((paths.len() as u32).to_le_bytes());
    for (i, path) in paths.iter().enumerate() {
        record.extend((i as u32).to_le_bytes());
        for value in [0, u32::MAX, urls.len() as u32, 0] {
            topics.extend(value.to_le_bytes());
        }
        urls.extend([0; 8]);
        urls.extend((strings.len() as u32).to_le_bytes());
        strings.extend([0; 8]);
        strings.extend(path.bytes());
        strings.push(0);
    }
    record.extend([0; 8]);
    let mut tree = vec![0; 76 + 2048];
    tree[..2].copy_from_slice(b";)");
    tree[4..6].copy_from_slice(&2048u16.to_le_bytes());
    tree[6..9].copy_from_slice(b"X44");
    for offset in [38, 44, 56] {
        tree[offset] = 1;
    }
    let spare = u16::try_from(2048 - 12 - record.len()).unwrap();
    tree[76..78].copy_from_slice(&spare.to_le_bytes());
    tree[78..80].copy_from_slice(&1u16.to_le_bytes());
    tree[88..88 + record.len()].copy_from_slice(&record);
    let streams = BTreeMap::from([
        ("/$WWAssociativeLinks/BTree", tree),
        ("/#TOPICS", topics),
        ("/#URLTBL", urls),
        ("/#URLSTR", strings),
        ("/_cHiMeRa/hidden.htm", b"reserved".to_vec()),
        ("/asset.png", b"image".to_vec()),
        ("/index.htm", b"<p>page</p>".to_vec()),
    ]);
    let book = book_with_streams(streams);
    let pages = book.alink_pages(&["a"], 100).unwrap().unwrap();
    assert_eq!(pages.len(), 100);
    for (i, page) in pages.iter().enumerate() {
        assert_eq!(page.path, "/index.htm");
        assert_eq!(page.fragment, Some(format!("part{i}")));
        assert!(page_url("", &page.path, page.fragment.as_deref()).is_ok());
    }
}

#[test]
fn benchmark_toc_keeps_groups_without_targets() {
    let path = std::env::var_os("CHIMERA_BENCHMARK_CHM")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("CHIMERA_CORPUS_C")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/corpus-c")
                })
                .join("DND.26.09.13.chm")
        });
    if !path.is_file() {
        return;
    }
    let book = Book::open(&path).unwrap();
    let toc = book.toc().unwrap();
    let groups = toc
        .nodes
        .iter()
        .filter_map(|n| n.parent_id)
        .collect::<BTreeSet<_>>();
    let labels = toc
        .nodes
        .iter()
        .filter(|n| groups.contains(&n.id) && n.path.is_none())
        .count();
    let invalid = toc
        .nodes
        .iter()
        .filter(|n| {
            n.path
                .as_deref()
                .is_some_and(|p| p.to_ascii_lowercase().ends_with(".hhc"))
        })
        .count();
    eprintln!(
        "benchmark toc={} groups_without_page={labels} hhc_targets={invalid}",
        toc.nodes.len()
    );
    assert!(labels > 0);
    assert_eq!(invalid, 0);
}

#[test]
fn empty_sitemap_targets_do_not_navigate_to_the_contents_file() {
    let book = book_with_streams(BTreeMap::from([
        ("/contents.hhc", vec![]),
        ("/index.htm", vec![]),
    ]));
    let mut sitemap = chimera_chm::sitemap::Sitemap {
        source: Some("/contents.hhc".into()),
        ..Default::default()
    };
    let page = SitemapItem {
        local: Some("index.htm".into()),
        ..Default::default()
    };
    sitemap.items.push(SitemapItem {
        local: Some(String::new()),
        image_number: Some(9),
        children: vec![page],
        ..Default::default()
    });
    sitemap.items.push(SitemapItem {
        local: Some("  ".into()),
        url: Some("index.htm#intro".into()),
        ..Default::default()
    });
    let toc = book.sitemap(&sitemap);
    assert!(toc.nodes[0].path.is_none() && toc.nodes[0].href.is_none());
    assert_eq!(
        serde_json::to_value(&toc.nodes[0]).unwrap()["image_number"],
        9
    );
    assert_eq!(toc.nodes[1].parent_id, Some(0));
    assert_eq!(toc.nodes[1].path.as_deref(), Some("/index.htm"));
    assert_eq!(toc.nodes[2].fragment.as_deref(), Some("intro"));
    assert!(!toc.by_path.contains_key("/contents.hhc"));
}

#[test]
fn resolve_page_target_and_protocol_use_the_same_paths() {
    for mapped in [false, true] {
        let mut book = book_with_streams(BTreeMap::from([
            ("/A.htm", b"<p>Uppercase</p>".to_vec()),
            ("/a.htm", b"<p>Lowercase</p>".to_vec()),
            ("/a.htm?x", b"<p>Question in filename</p>".to_vec()),
            ("/100%.htm", b"<p>Percent</p>".to_vec()),
            ("/hash#.htm", b"<p>Hash</p>".to_vec()),
            ("/hash%23.htm", b"<p>Literal escape</p>".to_vec()),
            ("/plus+semi;.htm", b"<p>Plus and semicolon</p>".to_vec()),
            ("/乗.htm", b"<p>GBK</p>".to_vec()),
            ("/_chimera/private.htm", b"<p>Reserved</p>".to_vec()),
        ]));
        book.path_encoding = encoding_for_lcid(0x0804);
        let sessions = Sessions::new(mapped);
        let generation = sessions.generation().unwrap();
        let other = sessions
            .open(crate::tests::sample("basic-utf8.chm"), generation, None)
            .unwrap();
        let session = sessions.open(Arc::new(book), generation, None).unwrap();
        for (wire, actual) in [
            ("/hash%23.htm", "/hash#.htm"),
            ("/hash%2523.htm", "/hash%23.htm"),
        ] {
            let locator = Locator::page(session.book.id.clone(), wire);
            assert_eq!(session.book.locator_page(&locator).unwrap().path, actual);
        }
        let serve = |url: &str| {
            let request = Request::builder()
                .uri(url.split('#').next().unwrap())
                .body(Vec::new())
                .unwrap();
            sessions.serve(crate::MAIN, &request, false)
        };
        for (raw, path, canonical, expected) in [
            (
                "%81%5C.htm#%81%5C",
                "/乗.htm",
                "%E4%B9%97.htm#%E4%B9%97",
                "GBK",
            ),
            ("100%25.htm", "/100%.htm", "100%25.htm", "Percent"),
            ("hash%23.htm", "/hash%23.htm", "hash%23.htm", "Hash"),
            (
                "hash%2523.htm",
                "/hash%2523.htm",
                "hash%2523.htm",
                "Literal escape",
            ),
            ("dir/%2e%2e/A.htm", "/A.htm", "A.htm", "Uppercase"),
            ("dir/../a.htm", "/a.htm", "a.htm", "Lowercase"),
            ("a.HTM", "/A.htm", "A.htm", "Uppercase"),
            (
                "plus+semi;.htm",
                "/plus+semi;.htm",
                "plus%2Bsemi%3B.htm",
                "Plus and semicolon",
            ),
            (
                "a.htm%3Fx?y+z;a?b",
                "/a.htm?x",
                "a.htm%3Fx?y+z;a?b",
                "Question in filename",
            ),
            ("a.htm?x", "/a.htm", "a.htm?x", "Lowercase"),
        ] {
            let href = format!("{}{raw}", session.base);
            let target = session.resolve_page_target(&href).unwrap();
            assert!(target.exists);
            assert_eq!(target.path, path);
            assert_eq!(target.url, format!("{}{canonical}", session.base));
            assert_eq!(
                target.query.as_deref(),
                raw.split('#')
                    .next()
                    .unwrap()
                    .split_once('?')
                    .map(|(_, q)| q)
            );
            assert_eq!(
                target.fragment.as_deref(),
                raw.contains('#').then_some("乗")
            );
            for url in [&href, &target.url] {
                let response = serve(url);
                assert_eq!(response.status(), StatusCode::OK);
                assert!(String::from_utf8_lossy(response.body()).contains(expected));
            }
        }
        let missing = session
            .resolve_page_target(&format!("{}dir/../missing.htm?", session.base))
            .unwrap();
        assert!(!missing.exists);
        assert_eq!(missing.path, "/missing.htm");
        assert_eq!(missing.query.as_deref(), Some(""));
        assert_eq!(serve(&missing.url).status(), StatusCode::NOT_FOUND);
        for relative in [
            "../a.htm",
            "_chimera/bridge.js",
            "dir/%2E%2E/%5fCHIMERA/private.htm",
        ] {
            let href = format!("{}{relative}", session.base);
            assert!(matches!(
                session.resolve_page_target(&href),
                Err(ApiError::InvalidInput)
            ));
        }
        assert!(matches!(
            session.resolve_page_target(&format!("{}a.htm", other.base)),
            Err(ApiError::InvalidInput),
        ));
        assert!(matches!(
            session.resolve_page_target(&format!(
                "{}a.htm?q={}",
                session.base,
                "a".repeat(MAX_LINK)
            )),
            Err(ApiError::InvalidInput),
        ));
    }
}

#[test]
fn metadata_navigation_preserves_query_before_fragment() {
    let topic = b"TOPIC.htm?view=2&v=%23&v=a+b#part%20one\0";
    let mut system = 3u32.to_le_bytes().to_vec();
    system.extend(2u16.to_le_bytes());
    system.extend(u16::try_from(topic.len()).unwrap().to_le_bytes());
    system.extend(topic);
    let book = book_with_streams(BTreeMap::from([
        ("/#SYSTEM", system),
        ("/topic.htm", b"<p>page</p>".to_vec()),
    ]));
    let default = book.default_page().unwrap();
    assert_eq!(
        default.url("chm://localhost/test/").unwrap(),
        "chm://localhost/test/topic.htm?view=2&v=%23&v=a+b#part%20one"
    );
    assert_eq!(
        book.cross_book_page("/", Some("other"))
            .unwrap()
            .url("")
            .unwrap(),
        "topic.htm?view=2&v=%23&v=a+b#other"
    );
    assert_eq!(
        book.info().unwrap().default_topic.as_deref(),
        Some("/topic.htm?view=2&v=%23&v=a+b#part one")
    );
    let sitemap = chimera_chm::sitemap::Sitemap {
        source: Some("/folder/toc.hhc".into()),
        items: [
            "../topic.htm?view=2&v=%23&v=a+b#part%20one",
            "../topic.htm?#anchor",
            "../topic.htm#part?foo",
            "../topic.htm?word=中文 字&x=?",
        ]
        .into_iter()
        .map(|href| SitemapItem {
            local: Some(href.into()),
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    };
    let toc = book.sitemap(&sitemap);
    let query = |i: usize| serde_json::to_value(&toc.nodes[i]).unwrap()["query"].clone();
    assert_eq!(query(0), "view=2&v=%23&v=a+b");
    assert_eq!(query(1), "");
    assert!(query(2).is_null());
    assert_eq!(toc.nodes[2].fragment.as_deref(), Some("part?foo"));
    assert_eq!(query(3), "word=%E4%B8%AD%E6%96%87%20%E5%AD%97&x=?");
}
