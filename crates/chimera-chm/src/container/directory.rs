//! ITSF 文件布局和 ITSP 目录。索引与叶链分别校验，不用递归遍历不可信的树。
use super::binary::{bytes, corrupt, end, limit, read, u32_at, u64_at};
use super::{Entry, Limits, MAX_DIRECTORY_CHUNK_SIZE, Section};
use crate::encoding::encoding_for_lcid;
use crate::{RandomAccess, Result};

const NONE: u32 = u32::MAX;
const ITSP_LEN: u64 = 0x54;

pub(super) struct Directory {
    pub lcid: u32,
    pub data: u64,
    pub entries: Vec<Entry>,
}

struct Layout {
    lcid: u32,
    file_size: u64,
    data: u64,
    reserved: [std::ops::Range<u64>; 3],
    dir: u64,
    dir_len: u64,
}

impl Layout {
    fn parse(src: &dyn RandomAccess) -> Result<Self> {
        let mut itsf = [0; 0x60];
        read(src, 0, &mut itsf[..4])?;
        if &itsf[..4] != b"ITSF" {
            return Err(crate::ChmError::NotChm);
        }
        read(src, 4, &mut itsf[4..0x58])?;
        let version = u32_at(&itsf, 4);
        let header_len = u32_at(&itsf, 8) as u64;
        if !matches!((version, header_len), (2, 0x58) | (3, 0x60)) {
            return Err(corrupt("ITSF header", 4));
        }
        let info = u64_at(&itsf, 0x38);
        let info_len = u64_at(&itsf, 0x40);
        let dir = u64_at(&itsf, 0x48);
        let dir_len = u64_at(&itsf, 0x50);
        let info_end = end(info, info_len, src.len(), "ITSF file info")?;
        let dir_end = end(dir, dir_len, src.len(), "ITSF directory")?;
        if info_len < 0x18
            || info < header_len
            || dir < header_len
            || dir_len < ITSP_LEN
            || (info < dir_end && dir < info_end)
        {
            return Err(corrupt("ITSF sections", 0x38));
        }
        let mut file_info = [0; 0x18];
        read(src, info, &mut file_info)?;
        if u32_at(&file_info, 0) != 0x1fe || u64_at(&file_info, 8) != src.len() {
            return Err(corrupt("ITSF file info", info));
        }
        // 有的编译器把目录放在文件末尾，第 0 节采用绝对偏移（data = 0）。
        let data = if version == 3 {
            read(src, 0x58, &mut itsf[0x58..])?;
            u64_at(&itsf, 0x58)
        } else {
            dir_end
        };
        if data > src.len() {
            return Err(corrupt("ITSF data offset", 0x58));
        }

        Ok(Self {
            lcid: u32_at(&itsf, 0x14),
            file_size: src.len(),
            data,
            reserved: [0..header_len, info..info_end, dir..dir_end],
            dir,
            dir_len,
        })
    }

    fn parse_leaf(
        &self,
        mut rows: Rows<'_>,
        entries: &mut Vec<Entry>,
        total: &mut u64,
        limits: &Limits,
    ) -> Result<()> {
        while let Some(raw) = rows.name()? {
            limit("entry count", entries.len() as u64 + 1, limits.max_entries)?;
            *total = end(*total, raw.len() as u64, u64::MAX, "path bytes")?;
            limit("path bytes", *total, limits.max_total_path_bytes)?;
            let section = match rows.number()? {
                0 => Section::Uncompressed,
                1 => Section::Compressed,
                other => Section::Other(other),
            };
            let offset = rows.number()?;
            let length = rows.number()?;
            limit("entry length", length, limits.max_entry_length)?;
            let stop = end(offset, length, u64::MAX, "entry extent")?;
            if section == Section::Uncompressed {
                let last = end(self.data, stop, self.file_size, "section 0 extent")?;
                let start = last - length;
                if length != 0
                    && self
                        .reserved
                        .iter()
                        .any(|r| start < r.end && last > r.start)
                {
                    return Err(corrupt("section 0 overlap", start));
                }
            }
            let mut path = match std::str::from_utf8(raw) {
                Ok(name) => name.to_owned(),
                Err(_) => encoding_for_lcid(self.lcid)
                    .decode_without_bom_handling(raw)
                    .0
                    .into_owned(),
            };
            if !path.starts_with('/') {
                path.insert(0, '/');
            }
            entries.push(Entry {
                path,
                raw_path: raw.into(),
                section,
                offset,
                length,
            });
        }
        Ok(())
    }
}

impl Directory {
    pub fn parse(src: &dyn RandomAccess, limits: &Limits) -> Result<Self> {
        let layout = Layout::parse(src)?;
        let dir = layout.dir;
        let mut h = [0; ITSP_LEN as usize];
        read(src, dir, &mut h)?;
        let size = u32_at(&h, 16);
        let depth = u32_at(&h, 24);
        let root = u32_at(&h, 28);
        let head = u32_at(&h, 32);
        let tail = u32_at(&h, 36);
        let count = u32_at(&h, 44);
        limit(
            "directory chunks",
            count.into(),
            limits.max_directory_chunks,
        )?;
        if &h[..4] != b"ITSP"
            || u32_at(&h, 4) != 1
            || u64::from(u32_at(&h, 8)) != ITSP_LEN
            || u64::from(u32_at(&h, 68)) != ITSP_LEN
            || !(22..=MAX_DIRECTORY_CHUNK_SIZE).contains(&size)
            || head >= count
            || tail >= count
            || depth == 0
            || depth > count
            || (root == NONE && depth != 1)
            || u64::from(count).checked_mul(size.into()) != Some(layout.dir_len - ITSP_LEN)
        {
            return Err(corrupt("ITSP header", dir));
        }

        let mut pages = Pages {
            src,
            base: dir + ITSP_LEN,
            buf: bytes(size.into())?,
            marks: bytes(count.into())?,
        };
        if root != NONE {
            pages.check_index(root, depth)?;
        }
        let mut entries = Vec::new();
        let mut total = 0;
        let mut current = head;
        let mut previous = NONE;
        let mut before_head = NONE;
        while current != NONE {
            let (addr, page) = pages.leaf(current)?;
            let prev = u32_at(page, 12);
            if current == head {
                before_head = prev;
            } else if prev != previous {
                return Err(corrupt("PMGL previous", addr));
            }
            layout.parse_leaf(Rows::new(page, 20, addr)?, &mut entries, &mut total, limits)?;
            previous = current;
            current = u32_at(page, 16);
        }
        if previous != tail {
            return Err(corrupt("ITSP tail", dir));
        }
        // 某些书的 index_head 有前驱。和 chmlib 一样从 head 枚举，仍验证前驱链无环。
        let mut next = head;
        while before_head != NONE {
            let (addr, page) = pages.leaf(before_head)?;
            if u32_at(page, 16) != next {
                return Err(corrupt("PMGL next", addr));
            }
            next = before_head;
            before_head = u32_at(page, 12);
        }
        if pages.marks.iter().any(|&mark| mark != VISITED) {
            return Err(corrupt("unreachable directory chunk", dir));
        }
        entries.sort_by(|a, b| (&a.path, &a.raw_path).cmp(&(&b.path, &b.raw_path)));
        Ok(Self {
            lcid: layout.lcid,
            data: layout.data,
            entries,
        })
    }
}

const LEAF: u8 = 1;
const VISITED: u8 = 2;

struct Pages<'a> {
    src: &'a dyn RandomAccess,
    base: u64,
    buf: Vec<u8>,
    marks: Vec<u8>,
}

impl Pages<'_> {
    fn load(&mut self, id: u32) -> Result<u64> {
        let delta = u64::from(id)
            .checked_mul(self.buf.len() as u64)
            .ok_or_else(|| corrupt("ITSP chunk", self.base))?;
        let addr = end(self.base, delta, self.src.len(), "ITSP chunk")?;
        read(self.src, addr, &mut self.buf)?;
        Ok(addr)
    }

    fn check_index(&mut self, root: u32, depth: u32) -> Result<()> {
        let mut stack = Vec::new();
        let mark = self
            .marks
            .get_mut(root as usize)
            .ok_or_else(|| corrupt("PMGI root", self.base))?;
        if depth == 1 {
            *mark = LEAF;
        } else {
            *mark = VISITED;
            stack.push((root, depth));
        }
        while let Some((id, depth)) = stack.pop() {
            let addr = self.load(id)?;
            if !self.buf.starts_with(b"PMGI") {
                return Err(corrupt("PMGI signature", addr));
            }
            let mut rows = Rows::new(&self.buf, 8, addr)?;
            if rows.left == 0 {
                return Err(corrupt("empty PMGI", addr));
            }
            while rows.name()?.is_some() {
                let child =
                    usize::try_from(rows.number()?).map_err(|_| corrupt("PMGI child", addr))?;
                let mark = self
                    .marks
                    .get_mut(child)
                    .filter(|m| **m == 0)
                    .ok_or_else(|| corrupt("PMGI child or cycle", addr))?;
                if depth == 2 {
                    *mark = LEAF;
                } else {
                    *mark = VISITED;
                    stack.push((child as u32, depth - 1));
                }
            }
        }
        if self.marks.contains(&0) {
            return Err(corrupt("incomplete PMGI", self.base));
        }
        Ok(())
    }

    fn leaf(&mut self, id: u32) -> Result<(u64, &[u8])> {
        let mark = self
            .marks
            .get_mut(id as usize)
            .filter(|m| **m != VISITED)
            .ok_or_else(|| corrupt("PMGL link or cycle", self.base))?;
        *mark = VISITED;
        let addr = self.load(id)?;
        if !self.buf.starts_with(b"PMGL") {
            return Err(corrupt("PMGL signature", addr));
        }
        Ok((addr, &self.buf))
    }
}

struct Rows<'a> {
    data: &'a [u8],
    left: u16,
    addr: u64,
}

impl<'a> Rows<'a> {
    fn new(page: &'a [u8], header: usize, addr: u64) -> Result<Self> {
        let free = u32_at(page, 4) as usize;
        let data = page
            .len()
            .checked_sub(free)
            .filter(|_| free >= 2)
            .and_then(|last| page.get(header..last))
            .ok_or_else(|| corrupt("directory free space", addr))?;
        let left = u16::from_le_bytes([page[page.len() - 2], page[page.len() - 1]]);
        Ok(Self { data, left, addr })
    }
    fn name(&mut self) -> Result<Option<&'a [u8]>> {
        if self.left == 0 {
            if !self.data.is_empty() {
                return Err(corrupt("directory record count", self.addr));
            }
            return Ok(None);
        }
        self.left -= 1;
        let len = self.number()?;
        let (raw, rest) = usize::try_from(len)
            .ok()
            .filter(|&n| n != 0)
            .and_then(|n| self.data.split_at_checked(n))
            .ok_or_else(|| corrupt("directory name", self.addr))?;
        self.data = rest;
        Ok(Some(raw))
    }
    fn number(&mut self) -> Result<u64> {
        let mut value = 0u64;
        for _ in 0..10 {
            let Some((&byte, rest)) = self.data.split_first() else {
                break;
            };
            self.data = rest;
            value = value
                .checked_mul(128)
                .ok_or_else(|| corrupt("ENCINT overflow", self.addr))?
                | u64::from(byte & 0x7f);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(corrupt("unterminated ENCINT", self.addr))
    }
}
