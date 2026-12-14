//! CHM 内部元数据：`#SYSTEM`、`#WINDOWS`、`#TOPICS`/`#URLTBL`/`#STRINGS`、`#TOCIDX`。
//!
//! **实现归属：WP1.2**。所有函数只依赖 [`ContainerRead`]，因此可以在 WP1.1 完成前
//! 基于 chmlib 参考读取器开发。移植 v1 的 `CHMSystemInfo` 及其测试。

mod alink;

use std::collections::BTreeMap;

use crate::container::ContainerRead;
use crate::encoding::{Encoding, encoding_for_lcid};
use crate::error::{ChmError, Result};

/// `#SYSTEM` 中的信息。缺失的字段为 `None`。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemInfo {
    /// `#SYSTEM` 版本号。
    pub version: u32,
    /// 书名。
    pub title: Option<String>,
    /// 默认页（内部路径，带前导 `/`）。
    pub default_topic: Option<String>,
    /// 目录文件（如 `/xxx.hhc`）。
    pub toc_file: Option<String>,
    /// 索引文件（如 `/xxx.hhk`）。
    pub index_file: Option<String>,
    /// 语言 ID。
    pub lcid: Option<u32>,
    /// 默认窗口名。
    pub default_window: Option<String>,
    /// 默认字体（`face,size,charset`）。
    pub default_font: Option<String>,
    /// 编译器版本字符串。
    pub compiler: Option<String>,
    /// 是否包含二进制目录（`#TOCIDX`）。
    pub has_binary_toc: bool,
    /// 是否包含二进制索引。
    pub has_binary_index: bool,
    /// 是否包含全文检索（`$FIftiMain`）。
    pub has_full_text_search: bool,
    /// 合并声明中引用的其他 CHM 文件名（分卷书）。
    pub merged_files: Vec<String>,
}

/// `#WINDOWS` 中的一个窗口定义（只保留阅读器关心的字段）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowDef {
    /// 窗口名。
    pub name: String,
    /// 窗口标题。
    pub caption: Option<String>,
    /// 目录文件。
    pub toc_file: Option<String>,
    /// 索引文件。
    pub index_file: Option<String>,
    /// 默认页。
    pub default_file: Option<String>,
    /// 主页。
    pub home_file: Option<String>,
}

/// `#TOPICS` 中的一个主题（与 `#URLTBL`、`#STRINGS` 联合解析）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    /// 主题序号（在 `#TOPICS` 中的位置）。
    pub index: u32,
    /// 标题（可能缺失）。
    pub title: Option<String>,
    /// 内部路径或 URL。
    pub local: String,
}

/// 二进制目录（`#TOCIDX`）的节点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocNode {
    /// 标题。
    pub title: String,
    /// 目标路径（可能带 fragment）。
    pub local: Option<String>,
    /// 子节点。
    pub children: Vec<TocNode>,
}

const MAX_STREAM_BYTES: u64 = 32 * 1024 * 1024;
const MAX_STRING_BYTES: usize = 64 * 1024;
const MAX_DECODED_BYTES: usize = 32 * 1024 * 1024;
const MAX_TOPICS: usize = 1_000_000;
const MAX_WINDOWS: usize = 4096;
const MAX_MERGES: usize = (4096 - 0x50) / 4;
pub(crate) const MAX_TOC_NODES: usize = 100_000;
const MAX_TOC_DEPTH: usize = 128;
const TOPIC_ROW_LEN: usize = 16;
const TOC_HEADER_LEN: usize = 4096;
const TOC_HAS_CHILDREN: u32 = 0x04;
const TOC_HAS_LOCAL: u32 = 0x08;

const SYSTEM: &str = "/#SYSTEM";
const IDXHDR: &str = "/#IDXHDR";
const STRINGS: &str = "/#STRINGS";
const WINDOWS: &str = "/#WINDOWS";
const TOPICS: &str = "/#TOPICS";
const URLTBL: &str = "/#URLTBL";
const URLSTR: &str = "/#URLSTR";
const TOCIDX: &str = "/#TOCIDX";

/// 读取 `#SYSTEM`。条目不存在时返回默认值（全部为 `None`）。
pub fn read_system(c: &dyn ContainerRead) -> Result<SystemInfo> {
    let Some(data) = read_stream(c, SYSTEM)? else {
        return Ok(SystemInfo::default());
    };
    let bytes = Bytes::new(SYSTEM, &data);
    let (version, records) = system_records(bytes)?;
    let lcid = system_lcid(&records)?;
    let mut decoder = StringDecoder::new(lcid.unwrap_or_else(|| c.header_lcid()));
    let mut text = |code: usize| decoder.decode(nul_prefix(records[code].unwrap_or_default()));

    let title = text(3)?;
    let default_topic = text(2)?.map(root_path);
    let toc_file = text(0)?.map(root_path);
    let index_file = text(1)?.map(root_path);
    let default_window = text(5)?;
    let compiler = text(9)?;
    let default_font = text(16)?;
    let merges = match records[13] {
        Some(data) => read_merges(c, Bytes::new(SYSTEM, data), &mut decoder),
        None => read_stream(c, IDXHDR).and_then(|data| match data {
            Some(data) => read_merges(c, Bytes::new(IDXHDR, &data), &mut decoder),
            None => Ok(Vec::new()),
        }),
    };
    let merged_files = merges.unwrap_or_else(|_| {
        if records[13].is_some() {
            log::debug!("Could not read CHM merge declarations from #SYSTEM record 13");
        } else {
            log::debug!("Could not read CHM merge declarations from #IDXHDR");
        }
        Vec::new()
    });
    let has_content = |path| c.entry(path).is_some_and(|entry| entry.length > 0);
    Ok(SystemInfo {
        version,
        title,
        default_topic,
        toc_file,
        index_file,
        lcid,
        default_window,
        default_font,
        compiler,
        has_binary_toc: has_content(TOCIDX),
        has_binary_index: has_content("/$WWKeywordLinks/BTree"),
        has_full_text_search: has_content("/$FIftiMain"),
        merged_files,
    })
}

type SystemRecords<'a> = [Option<&'a [u8]>; 17];

fn system_records(bytes: Bytes<'_>) -> Result<(u32, SystemRecords<'_>)> {
    let version = bytes.u32(0)?;
    let mut records = [None; 17];
    let mut offset = 4;
    while offset < bytes.data.len() {
        let code = usize::from(bytes.u16(offset)?);
        let length_offset = bytes.add(offset, 2)?;
        let len = usize::from(bytes.u16(length_offset)?);
        let start = bytes.add(offset, 4)?;
        let payload = bytes.slice(start, len)?;
        if let Some(record) = records.get_mut(code) {
            record.get_or_insert(payload);
        }
        offset = bytes.add(start, len)?;
    }
    Ok((version, records))
}

fn system_lcid(records: &SystemRecords<'_>) -> Result<Option<u32>> {
    records[4]
        .map(|record| Bytes::new(SYSTEM, record).u32(0))
        .transpose()
        .map(|lcid| lcid.filter(|&value| value != 0))
}

fn read_merges(
    c: &dyn ContainerRead,
    header: Bytes<'_>,
    decoder: &mut StringDecoder,
) -> Result<Vec<String>> {
    if header.slice(0, 4)? != b"T#SM" {
        return Err(header.corrupt());
    }
    // #SYSTEM record 13 and #IDXHDR share this layout. Entries reference #STRINGS.
    let count = header.u32(0x48)? as usize;
    check_limit("merged CHM files", count, MAX_MERGES)?;
    if count == 0 {
        return Ok(Vec::new());
    }
    let offsets = header.slice(0x50, count * 4)?;
    let data = read_stream(c, STRINGS)?.unwrap_or_default();
    let strings = Bytes::new(STRINGS, &data);
    let mut merged = Vec::with_capacity(count);
    for record in Bytes::new(header.name, offsets).records(4) {
        let name = decoder
            .table_string(strings, record.u32(0)?)?
            .ok_or_else(|| header.corrupt())?;
        merged.push(name);
    }
    Ok(merged)
}

pub(crate) fn root_path(path: String) -> String {
    let path = path.replace('\\', "/");
    if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    }
}

/// 读取 `#WINDOWS`。条目不存在时返回空列表。
pub fn read_windows(c: &dyn ContainerRead) -> Result<Vec<WindowDef>> {
    let Some(data) = read_stream(c, WINDOWS)? else {
        return Ok(Vec::new());
    };
    let bytes = Bytes::new(WINDOWS, &data);
    let count = bytes.u32(0)? as usize;
    let width = bytes.u32(4)? as usize;
    check_limit("CHM windows", count, MAX_WINDOWS)?;
    if count == 0 {
        return Ok(Vec::new());
    }
    if width < 0x70 {
        return Err(bytes.corrupt());
    }
    let len = count.checked_mul(width).ok_or_else(|| bytes.corrupt())?;
    let rows = Bytes::new(WINDOWS, bytes.slice(8, len)?);
    let strings = read_stream(c, STRINGS)?.unwrap_or_default();
    let strings = Bytes::new(STRINGS, &strings);
    let mut decoder = metadata_decoder(c)?;
    rows.records(width)
        .map(|row| {
            let mut text = |offset| decoder.table_string(strings, row.u32(offset)?);
            Ok(WindowDef {
                name: text(0x08)?.unwrap_or_default(),
                caption: text(0x14)?,
                toc_file: text(0x60)?,
                index_file: text(0x64)?,
                default_file: text(0x68)?,
                home_file: text(0x6c)?,
            })
        })
        .collect()
}

/// 读取全部主题。条目不存在时返回空列表。
///
/// `#TOPICS` 每项给出标题在 `#STRINGS` 中的偏移和 `#URLTBL` 中的偏移；`#URLTBL` 项再给出
/// 路径字符串在 **`#URLSTR`** 中的偏移（不要把 `#URLTBL` 的偏移当作字符串）。所有偏移都要做越界检查。
pub fn read_topics(c: &dyn ContainerRead) -> Result<Vec<Topic>> {
    topics(c)?.collect()
}

/// 查询本书 X44 关联链接索引，按叶块顺序返回至多 `limit` 个去重主题。
/// 缺少可读取的索引时返回 `None`，存在索引但无匹配时返回空列表。
pub fn read_alink_topics(
    c: &dyn ContainerRead,
    keywords: &[&str],
    limit: usize,
) -> Result<Option<Vec<Topic>>> {
    alink::lookup(c, keywords, limit)
}

pub(crate) fn read_toc_topics(c: &dyn ContainerRead) -> Result<Vec<Topic>> {
    topics(c)?
        .filter(|topic| !matches!(topic, Ok(topic) if topic.local.is_empty()))
        .take(MAX_TOC_NODES)
        .collect()
}

fn topics(c: &dyn ContainerRead) -> Result<impl Iterator<Item = Result<Topic>>> {
    let rows = read_stream(c, TOPICS)?.filter(|rows| !rows.is_empty());
    let tables = rows.map(|rows| TopicTables::load(c, rows)).transpose()?;
    Ok(tables.into_iter().flat_map(|mut tables| {
        (0..tables.rows.len() / TOPIC_ROW_LEN).map(move |index| tables.topic(index as u32))
    }))
}

struct TopicTables {
    rows: Vec<u8>,
    strings: Vec<u8>,
    urls: Vec<u8>,
    url_strings: Vec<u8>,
    decoder: StringDecoder,
}

impl TopicTables {
    fn load(c: &dyn ContainerRead, rows: Vec<u8>) -> Result<Self> {
        if !rows.len().is_multiple_of(TOPIC_ROW_LEN) {
            return Err(Bytes::new(TOPICS, &rows).corrupt());
        }
        check_limit("CHM topics", rows.len() / TOPIC_ROW_LEN, MAX_TOPICS)?;
        Ok(Self {
            rows,
            strings: read_stream(c, STRINGS)?.unwrap_or_default(),
            urls: read_stream(c, URLTBL)?.unwrap_or_default(),
            url_strings: read_stream(c, URLSTR)?.unwrap_or_default(),
            decoder: metadata_decoder(c)?,
        })
    }

    fn title(&mut self, offset: u32) -> Result<Option<String>> {
        self.decoder
            .table_string(Bytes::new(STRINGS, &self.strings), offset)
    }

    fn topic(&mut self, index: u32) -> Result<Topic> {
        let rows = Bytes::new(TOPICS, &self.rows);
        let offset = (index as usize)
            .checked_mul(TOPIC_ROW_LEN)
            .ok_or_else(|| rows.corrupt())?;
        let row = Bytes::new(TOPICS, rows.slice(offset, TOPIC_ROW_LEN)?);
        let title_offset = row.u32(4)?;
        let urls = Bytes::new(URLTBL, &self.urls);
        let url_row = urls.slice(row.u32(8)? as usize, 12)?;
        let offset = Bytes::new(URLTBL, url_row).u32(8)? as usize;
        let strings = Bytes::new(URLSTR, &self.url_strings);
        // The local path follows the URL and frame-name offset fields.
        let local = self.decoder.c_string(strings, strings.add(offset, 8)?)?;
        let title = self.title(title_offset)?;
        Ok(Topic {
            index,
            title,
            local,
        })
    }
}

/// 读取二进制目录。条目不存在时返回 `None`。
pub fn read_binary_toc(c: &dyn ContainerRead) -> Result<Option<Vec<TocNode>>> {
    let Some(data) = read_stream(c, TOCIDX)? else {
        return Ok(None);
    };
    let header = Bytes::new(TOCIDX, &data);
    header.slice(0, TOC_HEADER_LEN)?;
    let start = header.u32(0)? as usize;
    let entries_offset = header.u32(4)? as usize;
    let local_count = header.u32(8)? as usize;
    let topics_offset = header.u32(12)? as usize;
    check_limit("binary TOC topic references", local_count, MAX_TOC_NODES)?;
    if local_count == 0 && start == 0 && topics_offset == 0 && entries_offset == 0 {
        return Ok(Some(Vec::new()));
    }
    if start < TOC_HEADER_LEN || start > topics_offset || topics_offset > entries_offset {
        return Err(header.corrupt());
    }
    // The auxiliary tables list only nodes with Local targets. Traverse the page/book
    // records instead so folders and sibling order are preserved.
    if header.add(topics_offset, local_count * 4)? > entries_offset {
        return Err(header.corrupt());
    }
    header.slice(entries_offset, local_count * 16)?;
    if start == topics_offset {
        return if local_count == 0 {
            Ok(Some(Vec::new()))
        } else {
            Err(header.corrupt())
        };
    }
    let nodes = Bytes::new(TOCIDX, header.slice(0, topics_offset)?);

    let rows = read_stream(c, TOPICS)?.unwrap_or_default();
    let mut tables = TopicTables::load(c, rows)?;
    binary_level(nodes, start, 1, &mut BTreeMap::new(), &mut tables).map(Some)
}

fn binary_level(
    nodes: Bytes<'_>,
    mut offset: usize,
    depth: usize,
    visited: &mut BTreeMap<usize, usize>,
    tables: &mut TopicTables,
) -> Result<Vec<TocNode>> {
    let mut level = Vec::new();
    while offset != 0 {
        check_limit("binary TOC depth", depth, MAX_TOC_DEPTH)?;
        check_limit("binary TOC nodes", visited.len() + 1, MAX_TOC_NODES)?;
        if offset < TOC_HEADER_LEN || !offset.is_multiple_of(4) {
            return Err(nodes.corrupt());
        }
        let flags = nodes.u32(nodes.add(offset, 4)?)?;
        let has_children = flags & TOC_HAS_CHILDREN != 0;
        // 带子节点的记录末尾还有首个子节点的偏移和一个保留字段。
        let width = if has_children { 28 } else { 20 };
        let node = Bytes::new(TOCIDX, nodes.slice(offset, width)?);
        let end = nodes.add(offset, width)?;
        // 目录深度优先遍历的顺序可以不同于记录在流中的顺序。
        if visited
            .range(..end)
            .next_back()
            .is_some_and(|(_, &previous_end)| previous_end > offset)
        {
            return Err(nodes.corrupt());
        }
        visited.insert(offset, end);
        let reference = node.u32(8)?;
        let (title, local) = if flags & TOC_HAS_LOCAL != 0 {
            let Topic { title, local, .. } = tables.topic(reference)?;
            let title = title.unwrap_or_else(|| local.clone());
            let local = (!local.is_empty()).then_some(local);
            (title, local)
        } else {
            (tables.title(reference)?.unwrap_or_default(), None)
        };
        let children = if has_children {
            let first = node.u32(20)? as usize;
            binary_level(nodes, first, depth + 1, visited, tables)?
        } else {
            Vec::new()
        };
        level.push(TocNode {
            title,
            local,
            children,
        });
        offset = node.u32(16)? as usize;
    }
    Ok(level)
}

fn read_stream(c: &dyn ContainerRead, name: &'static str) -> Result<Option<Vec<u8>>> {
    let Some(entry) = c.entry(name) else {
        return Ok(None);
    };
    if entry.length > MAX_STREAM_BYTES {
        return Err(ChmError::LimitExceeded {
            what: name,
            limit: MAX_STREAM_BYTES,
        });
    }
    let data = c.read(entry)?;
    if data.len() as u64 != entry.length {
        return Err(Bytes::new(name, &data).corrupt());
    }
    Ok(Some(data))
}

fn metadata_decoder(c: &dyn ContainerRead) -> Result<StringDecoder> {
    let lcid = if let Some(data) = read_stream(c, SYSTEM)? {
        system_lcid(&system_records(Bytes::new(SYSTEM, &data))?.1)?
    } else {
        None
    };
    Ok(StringDecoder::new(lcid.unwrap_or_else(|| c.header_lcid())))
}

fn check_limit(what: &'static str, value: usize, max: usize) -> Result<()> {
    if value > max {
        Err(ChmError::LimitExceeded {
            what,
            limit: max as u64,
        })
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Bytes<'a> {
    name: &'static str,
    data: &'a [u8],
}

impl<'a> Bytes<'a> {
    fn new(name: &'static str, data: &'a [u8]) -> Self {
        Self { name, data }
    }

    fn corrupt(self) -> ChmError {
        // The parser only knows offsets within the decompressed streams.
        ChmError::Corrupt {
            what: self.name,
            offset: None,
        }
    }

    fn add(self, offset: usize, len: usize) -> Result<usize> {
        offset.checked_add(len).ok_or_else(|| self.corrupt())
    }

    fn slice(self, offset: usize, len: usize) -> Result<&'a [u8]> {
        let end = self.add(offset, len)?;
        self.data.get(offset..end).ok_or_else(|| self.corrupt())
    }

    fn u16(self, offset: usize) -> Result<u16> {
        let bytes = self
            .slice(offset, 2)?
            .try_into()
            .map_err(|_| self.corrupt())?;
        Ok(u16::from_le_bytes(bytes))
    }

    fn u32(self, offset: usize) -> Result<u32> {
        let bytes = self
            .slice(offset, 4)?
            .try_into()
            .map_err(|_| self.corrupt())?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn records(self, len: usize) -> impl Iterator<Item = Self> {
        self.data
            .chunks_exact(len)
            .map(move |record| Self::new(self.name, record))
    }
}

struct StringDecoder {
    encoding: &'static Encoding,
    decoded_bytes: usize,
}

impl StringDecoder {
    fn new(lcid: u32) -> Self {
        Self {
            encoding: encoding_for_lcid(lcid),
            decoded_bytes: 0,
        }
    }

    fn decode(&mut self, raw: &[u8]) -> Result<Option<String>> {
        if raw.is_empty() {
            return Ok(None);
        }
        check_limit("metadata string length", raw.len(), MAX_STRING_BYTES)?;
        // CHMs commonly mix UTF-8 paths with strings in the book's Windows code page.
        let text = match std::str::from_utf8(raw) {
            Ok(text) => std::borrow::Cow::Borrowed(text),
            Err(_) => self.encoding.decode_without_bom_handling(raw).0,
        };
        let remaining = MAX_DECODED_BYTES - self.decoded_bytes;
        if text.len() > remaining {
            return Err(ChmError::LimitExceeded {
                what: "decoded metadata strings",
                limit: MAX_DECODED_BYTES as u64,
            });
        }
        self.decoded_bytes += text.len();
        Ok(Some(text.into_owned()))
    }

    fn c_string(&mut self, table: Bytes<'_>, offset: usize) -> Result<String> {
        let tail = table.data.get(offset..).ok_or_else(|| table.corrupt())?;
        let window = &tail[..tail.len().min(MAX_STRING_BYTES + 1)];
        let raw = nul_prefix(window);
        if raw.len() == window.len() {
            check_limit("metadata string length", raw.len(), MAX_STRING_BYTES)?;
            return Err(table.corrupt());
        }
        Ok(self.decode(raw)?.unwrap_or_default())
    }

    fn table_string(&mut self, table: Bytes<'_>, offset: u32) -> Result<Option<String>> {
        if offset == 0 || offset == u32::MAX {
            return Ok(None);
        }
        let text = self.c_string(table, offset as usize)?;
        Ok((!text.is_empty()).then_some(text))
    }
}

fn nul_prefix(raw: &[u8]) -> &[u8] {
    raw.split(|&byte| byte == 0).next().unwrap_or_default()
}
