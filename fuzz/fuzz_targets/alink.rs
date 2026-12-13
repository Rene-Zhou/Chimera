#![no_main]

use std::ops::Range;
use std::sync::Arc;

use chimera_chm::{Chm, ContainerRead, Entry, Result, Section};

struct Streams {
    entries: Vec<Entry>,
    data: Vec<Vec<u8>>,
}

impl ContainerRead for Streams {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }

    fn header_lcid(&self) -> u32 {
        0x0409
    }

    fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        self.read_range(entry, 0..entry.length)
    }

    fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>> {
        let end = range.end.min(entry.length);
        let start = range.start.min(end);
        Ok(self.data[entry.offset as usize][start as usize..end as usize].to_vec())
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Some((&mode, data)) = data.split_first() else {
        return;
    };
    let tree = if mode % 2 == 0 {
        data[..data.len().min(64 * 1024)].to_vec()
    } else {
        // 固定一个合法的头，直接变异叶节点，避免每次都在签名检查处退出。
        let data = &data[..data.len().min(2048 - 12)];
        let mut tree = vec![0; 76 + 2048];
        tree[..2].copy_from_slice(b";)");
        tree[4..6].copy_from_slice(&2048u16.to_le_bytes());
        tree[6..9].copy_from_slice(b"X44");
        for offset in [38, 44, 56] {
            tree[offset] = 1;
        }
        tree[76..78].copy_from_slice(&((2048 - 12 - data.len()) as u16).to_le_bytes());
        tree[78..80].copy_from_slice(&u16::from(mode / 2 + 1).to_le_bytes());
        tree[88..88 + data.len()].copy_from_slice(data);
        tree
    };
    let mut streams = Streams {
        entries: Vec::new(),
        data: Vec::new(),
    };
    for (path, bytes) in [
        ("/$WWAssociativeLinks/BTree", tree),
        ("/#TOPICS", vec![0; 16]),
        ("/#URLSTR", b"\0\0\0\0\0\0\0\0index.htm\0".to_vec()),
        ("/#URLTBL", vec![0; 12]),
    ] {
        streams.entries.push(Entry {
            path: path.into(),
            raw_path: path.as_bytes().into(),
            section: Section::Uncompressed,
            offset: streams.data.len() as u64,
            length: bytes.len() as u64,
        });
        streams.data.push(bytes);
    }
    let _ = Chm::from_container(Arc::new(streams)).alink_topics(&["a", "甲", ""], 1024);
});
