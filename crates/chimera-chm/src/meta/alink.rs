//! CHM 内嵌的 X44 关联链接叶块。主题序号沿用 #TOPICS。
use std::collections::HashSet;

use crate::container::ContainerRead;
use crate::error::Result;

use super::{Bytes, TOPICS, Topic, TopicTables, read_stream};

const BTREE: &str = "/$WWAssociativeLinks/BTree";
const HEADER: usize = 76;
const BLOCK_HEADER: usize = 12;
const BLOCK_LEN: usize = 2048;

pub(super) fn lookup(
    container: &dyn ContainerRead,
    keywords: &[&str],
    limit: usize,
) -> Result<Option<Vec<Topic>>> {
    let Some(data) = read_stream(container, BTREE)?.filter(|data| !data.is_empty()) else {
        return Ok(None);
    };
    let tree = Bytes::new(BTREE, &data);
    tree.slice(0, HEADER)?;
    if tree.slice(0, 2)? != b";)" {
        return Err(tree.corrupt());
    }
    if tree.slice(6, 4)? != b"X44\0" || tree.u16(4)? as usize != BLOCK_LEN || tree.u32(56)? != 1 {
        return Ok(None);
    }
    if tree.u32(44)? == 0 {
        return Ok(None);
    }
    let count = tree.u32(38)? as usize;
    let last_leaf = tree.u32(26)? as usize;
    let length = count.checked_mul(BLOCK_LEN).ok_or_else(|| tree.corrupt())?;
    let (blocks, _) = tree.slice(HEADER, length)?.as_chunks::<BLOCK_LEN>();
    if last_leaf >= count {
        return Err(tree.corrupt());
    }
    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    for data in blocks.iter().take(last_leaf + 1) {
        let block = Bytes::new(BTREE, data);
        let end = BLOCK_LEN
            .checked_sub(block.u16(0)? as usize)
            .ok_or_else(|| block.corrupt())?;
        let entries = Bytes::new(BTREE, block.slice(0, end)?);
        let mut offset = BLOCK_HEADER;
        for _ in 0..block.u16(2)? {
            let (name, header) = utf16z(entries, offset)?;
            let see_also = entries.u16(header)? != 0;
            let pairs = entries.u32(entries.add(header, 12)?)? as usize;
            let payload = entries.add(header, 16)?;
            let end = if see_also {
                utf16z(entries, payload)?.1
            } else {
                let width = pairs.checked_mul(4).ok_or_else(|| block.corrupt())?;
                let values = entries.slice(payload, width)?;
                if selected.len() < limit && keywords.contains(&name.as_str()) {
                    for row in Bytes::new(BTREE, values).records(4) {
                        let index = row.u32(0)?;
                        if seen.insert(index) {
                            selected.push(index);
                            if selected.len() == limit {
                                break;
                            }
                        }
                    }
                }
                entries.add(payload, width)?
            };
            entries.slice(end, 8)?; // 叶记录末尾的两个 DWORD。
            offset = entries.add(end, 8)?;
        }
        if offset != end {
            return Err(block.corrupt());
        }
    }
    if selected.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let rows = read_stream(container, TOPICS)?.unwrap_or_default();
    let mut tables = TopicTables::load(container, rows)?;
    selected
        .into_iter()
        .map(|index| tables.topic(index))
        .collect::<Result<_>>()
        .map(Some)
}

fn utf16z(bytes: Bytes<'_>, start: usize) -> Result<(String, usize)> {
    let mut offset = start;
    let mut units = Vec::new();
    loop {
        let unit = bytes.u16(offset)?;
        offset = bytes.add(offset, 2)?;
        if unit == 0 {
            let text = String::from_utf16(&units).map_err(|_| bytes.corrupt())?;
            return Ok((text, offset));
        }
        units.push(unit);
    }
}
