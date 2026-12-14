//! 跨书清单 v1。先验证原始输入和分母，逐书检查可索引页面，不调用检索。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use chimera_chm::{BytesSource, Chm};
use chimera_content::path::PathIndex;
use chimera_index::{BookIndex, MatchMode};
use chimera_locator::{BookId, Locator};
use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::{Relevant, build_chm, html_entry, read_page};

// 标准 map 在反序列化时会保留最后一个值。在 JSON 解转义后、覆盖前拒绝重键。
fn unique_map<'de, D, V>(deserializer: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Unique<V>(std::marker::PhantomData<V>);
    impl<'de, V: Deserialize<'de>> Visitor<'de> for Unique<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("以唯一书名为键的对象")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut input: M) -> Result<Self::Value, M::Error> {
            let mut map = BTreeMap::new();
            while let Some(key) = input.next_key::<String>()? {
                if map.contains_key(&key) {
                    return Err(M::Error::custom("重复书名"));
                }
                map.insert(key, input.next_value()?);
            }
            Ok(map)
        }
    }
    deserializer.deserialize_map(Unique(std::marker::PhantomData))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    schema_version: u32,
    #[serde(deserialize_with = "unique_map")]
    pub books: BTreeMap<String, BookId>,
    pub queries: Vec<Query>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    pub q: String,
    #[serde(default)]
    pub mode: MatchMode,
    #[serde(deserialize_with = "unique_map")]
    pub relevant: BTreeMap<String, Vec<Relevant>>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Freeze {
    manifest_sha256: BookId,
    pub books: usize,
    pub queries: usize,
    pub pairs: usize,
}

impl Manifest {
    pub fn parse(json: &[u8]) -> Result<(Self, Freeze)> {
        let manifest: Self =
            serde_json::from_slice(json).map_err(|_| anyhow::anyhow!("跨书金标 JSON 无效"))?;
        ensure!(
            manifest.schema_version == 1
                && manifest.books.len() > 1
                && !manifest.queries.is_empty(),
            "跨书清单格式错误"
        );
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for (name, book) in &manifest.books {
            let folded = name.to_lowercase();
            ensure!(
                Path::new(name).file_name().and_then(|s| s.to_str()) == Some(name)
                    && !name.contains(['/', '\\', ':'])
                    && folded.ends_with(".chm")
                    && names.insert(folded)
                    && ids.insert(book),
                "书名或书籍身份无效"
            );
        }
        let mut seen = HashSet::new();
        let mut pairs = 0;
        for case in &manifest.queries {
            let text = case.q.trim();
            ensure!(
                !text.is_empty() && seen.insert((text, case.mode == MatchMode::ExactPhrase)),
                "跨书查询为空或重复"
            );
            ensure!(!case.relevant.is_empty(), "跨书查询缺少目标书");
            for (name, pages) in &case.relevant {
                ensure!(manifest.books.contains_key(name), "目标书未登记");
                ensure!(pages.iter().any(|p| p.grade == 2), "每本目标书须有权威页");
                ensure!(pages.iter().all(|p| matches!(p.grade, 1 | 2)), "等级无效");
            }
            pairs += case.relevant.len();
        }
        let freeze = Freeze {
            manifest_sha256: BookId::from_content(json),
            books: manifest.books.len(),
            queries: manifest.queries.len(),
            pairs,
        };
        Ok((manifest, freeze))
    }

    // 仅验收及开发评测传入临时索引目录。每本书只读取一次，按已验哈希的字节建索引。
    pub fn prepare(
        &mut self,
        root: &Path,
        dir: Option<&Path>,
    ) -> Result<BTreeMap<BookId, BookIndex>> {
        let mut indexes = BTreeMap::new();
        for (name, book) in &self.books {
            let bytes = fs::read(root.join(name))?;
            ensure!(
                BookId::from_content(&bytes) == *book,
                "书与金标的 SHA-256 不符"
            );
            let chm = Chm::open(Arc::new(BytesSource::new(bytes)))?;
            let reader = chm.container();
            let paths = PathIndex::build(reader.as_ref());
            // 路径索引在大小写冲突时会选一个条目。评测不能凭这个顺序消歧。
            let mut counts = HashMap::new();
            for entry in reader.entries().iter().filter(|e| html_entry(e)) {
                *counts.entry(entry.path.to_lowercase()).or_insert(0usize) += 1;
            }
            let mut checked = HashSet::new();
            for pages in self
                .queries
                .iter_mut()
                .filter_map(|q| q.relevant.get_mut(name))
            {
                let mut seen = HashSet::new();
                for page in pages {
                    let id = paths.lookup(&page.path).context("目标页不存在")?;
                    let entry = &reader.entries()[id];
                    ensure!(
                        counts.get(&entry.path.to_lowercase()) == Some(&1) && seen.insert(id),
                        "目标页重复、有歧义或不可索引"
                    );
                    Locator::page(book.clone(), &entry.path).validate()?;
                    // 预检只读目标页。实际评测由建索引路径读取全部页面。
                    if dir.is_none() && checked.insert(id) {
                        read_page(&chm, entry)?;
                    }
                    page.path.clone_from(&entry.path);
                }
            }
            if let Some(dir) = dir {
                let (index, _) = build_chm(&chm, &dir.join(book.as_str()), book.clone())?;
                indexes.insert(book.clone(), index);
            }
        }
        Ok(indexes)
    }
}
