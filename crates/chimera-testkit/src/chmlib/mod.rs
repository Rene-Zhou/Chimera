use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;

use chimera_chm::encoding::encoding_for_lcid;
use chimera_chm::{ChmError, ContainerRead, Entry, Limits, Result, Section};

mod ffi;

/// 使用 vendored chmlib 的参考容器读取器。
///
/// 用于受信任的测试语料（合成样本与已知可读的书籍）。
pub struct ChmlibReader {
    handle: Mutex<ffi::Handle>,
    entries: Vec<Entry>,
    lcid: u32,
}

impl ChmlibReader {
    /// 打开 CHM 文件并枚举条目。
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let lcid = header_lcid(path)?;
        let mut handle = ffi::Handle::open(path)?;
        let mut entries = handle.entries(lcid)?;
        entries.sort_by(|a, b| (&a.path, &a.raw_path).cmp(&(&b.path, &b.raw_path)));
        Ok(Self {
            handle: Mutex::new(handle),
            entries,
            lcid,
        })
    }

    fn entry_index(&self, path: &str) -> usize {
        self.entries
            .partition_point(|entry| entry.path.as_str() < path)
    }
}

impl ContainerRead for ChmlibReader {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries
            .get(self.entry_index(path))
            .filter(|entry| entry.path == path)
    }

    fn header_lcid(&self) -> u32 {
        self.lcid
    }

    fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        self.read_range(entry, 0..entry.length)
    }

    fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>> {
        if !self.entries[self.entry_index(&entry.path)..]
            .iter()
            .take_while(|candidate| candidate.path == entry.path)
            .any(|candidate| candidate == entry)
        {
            return Err(ChmError::NotFound(entry.path.clone()));
        }
        let space = match entry.section {
            Section::Uncompressed => 0,
            Section::Compressed => 1,
            Section::Other(space) => {
                return Err(ChmError::Unsupported(format!("CHM section {space}")));
            }
        };
        let end = range.end.min(entry.length);
        let length = end.saturating_sub(range.start);
        if length == 0 {
            return Ok(Vec::new());
        }
        let limit = Limits::default().max_entry_length;
        if length > limit {
            return Err(ChmError::LimitExceeded {
                what: "chmlib read length",
                limit,
            });
        }
        let mut handle = self.handle.lock().map_err(|_| ChmError::Corrupt {
            what: "chmlib handle lock",
            offset: None,
        })?;
        handle.read(entry, space, range.start, length)
    }
}

fn header_lcid(path: &Path) -> Result<u32> {
    let mut file = File::open(path)?;
    let mut field = [0; 4];
    file.read_exact(&mut field)?;
    if &field != b"ITSF" {
        return Err(ChmError::NotChm);
    }

    // Sources/CChmlib/chm_lib.c 中 chmItsfHeader 的 lang_id 字段位于 0x14。
    file.seek(SeekFrom::Start(0x14))?;
    file.read_exact(&mut field)?;
    Ok(u32::from_le_bytes(field))
}

fn entry_from_raw(raw_path: Box<[u8]>, space: u32, offset: u64, length: u64, lcid: u32) -> Entry {
    let decoded = std::str::from_utf8(&raw_path).map_or_else(
        |_| {
            encoding_for_lcid(lcid)
                .decode_without_bom_handling(&raw_path)
                .0
        },
        std::borrow::Cow::Borrowed,
    );
    let path = if decoded.starts_with('/') {
        decoded.into_owned()
    } else {
        format!("/{decoded}")
    };
    let section = match space {
        0 => Section::Uncompressed,
        1 => Section::Compressed,
        other => Section::Other(u64::from(other)),
    };
    Entry {
        path,
        raw_path,
        section,
        offset,
        length,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_decodes_utf8_first_and_then_header_lcid() {
        let utf8 = entry_from_raw("/星图.htm".as_bytes().into(), 1, 0, 0, 0x0404);
        let gbk = entry_from_raw(b"/\xd0\xc7\xcd\xbc.htm".as_slice().into(), 0, 0, 0, 0x0804);
        let meta = entry_from_raw(b"::DataSpace/".as_slice().into(), 17, 0, 0, 0x0409);
        assert_eq!(utf8.path, "/星图.htm");
        assert_eq!(utf8.section, Section::Compressed);
        assert_eq!(gbk.path, utf8.path);
        assert_eq!(&*gbk.raw_path, b"/\xd0\xc7\xcd\xbc.htm");
        assert_eq!(gbk.section, Section::Uncompressed);
        assert_eq!(meta.path, "/::DataSpace/");
        assert_eq!(&*meta.raw_path, b"::DataSpace/");
        assert_eq!(meta.section, Section::Other(17));
    }
}
