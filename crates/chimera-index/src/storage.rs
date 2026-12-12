use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;

use chimera_locator::BookId;
use serde::{Deserialize, Serialize};
use tantivy::schema::{
    Facet, Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions,
};
use tantivy::{Index, ReloadPolicy, TantivyDocument};
use tempfile::{NamedTempFile, TempDir};

use super::analyzer::{Analyzer, normalize};
use super::{BookIndex, INDEX_SCHEMA_VERSION, IndexError, PageInput, PageSourceError, Progress};

#[derive(Debug)]
pub(super) struct Fields {
    book: Field,
    pub path: Field,
    pub title: Field,
    pub headings: Field,
    pub section: Field,
    pub ancestors: Field,
    pub body: Field,
    pub singles: Field,
    pub original: Field,
    pub display: Field,
    pub trail: Field,
}

fn schema() -> (Schema, Fields) {
    let mut builder = Schema::builder();
    let tokens = |name| {
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(name)
                .set_index_option(IndexRecordOption::WithFreqs),
        )
    };
    let fields = Fields {
        book: builder.add_text_field("book", STRING),
        path: builder.add_text_field("path", STORED),
        title: builder.add_text_field("title", tokens("both") | STORED),
        headings: builder.add_text_field("headings", tokens("both") | STORED),
        section: builder.add_text_field("section_title", tokens("both")),
        ancestors: builder.add_facet_field("toc_ancestors", ()),
        body: builder.add_text_field("body", tokens("words") | STORED),
        singles: builder.add_text_field("singles", tokens("singles")),
        original: builder.add_text_field("original", STORED),
        display: builder.add_text_field("display_title", STORED),
        trail: builder.add_text_field("section_path", STORED),
    };
    (builder.build(), fields)
}

pub(super) fn facet(id: u32) -> Facet {
    Facet::from_path([id.to_string()])
}

impl Fields {
    fn document(&self, book: &BookId, page: PageInput) -> Result<TantivyDocument, IndexError> {
        if !page.path.starts_with('/') || page.path.contains('#') {
            return Err(PageSourceError {
                path: page.path,
                message: "页面路径未规范化".into(),
            }
            .into());
        }
        let mut doc = TantivyDocument::default();
        doc.add_text(self.book, book.as_str());
        doc.add_text(self.path, page.path);
        doc.add_text(self.title, normalize(&page.title));
        doc.add_text(self.display, page.title);
        for h in page.headings {
            doc.add_text(self.headings, normalize(&h));
        }
        for id in page.toc_ancestors {
            doc.add_facet(self.ancestors, facet(id));
        }
        for title in page.section_path {
            doc.add_text(self.section, normalize(&title));
            doc.add_text(self.trail, title);
        }
        let body = normalize(&page.text);
        if body != page.text {
            doc.add_text(self.original, page.text);
        }
        doc.add_text(self.body, &body);
        doc.add_text(self.singles, &body);
        Ok(doc)
    }
}

pub(super) fn corrupt(e: impl std::fmt::Display) -> IndexError {
    IndexError::Corrupt(e.to_string())
}

#[derive(Deserialize, Serialize)]
struct Current {
    version: u32,
    generation: String,
    book: BookId,
}

fn current(dir: &Path) -> Result<Option<Current>, IndexError> {
    let bytes = match fs::read(dir.join("CURRENT")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let meta: Current = serde_json::from_slice(&bytes).map_err(corrupt)?;
    if !meta.generation.strip_prefix("gen-").is_some_and(|suffix| {
        suffix.len() == 16 && suffix.bytes().all(|c| c.is_ascii_alphanumeric())
    }) {
        return Err(corrupt("无效的索引目录名"));
    }
    Ok(Some(meta))
}

fn load(dir: &Path, book: BookId) -> Result<BookIndex, IndexError> {
    let index = Index::open_in_dir(dir).map_err(corrupt)?;
    let (expected, fields) = schema();
    if index.schema() != expected {
        return Err(corrupt("字段和版本不符"));
    }
    // 固定这一代的段和文档存储。后续重建不会把已有句柄的书和数据混到一起。
    let reader = index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()
        .map_err(corrupt)?;
    Ok(BookIndex {
        book,
        fields,
        searcher: reader.searcher(),
    })
}

pub(super) fn open(dir: &Path) -> Result<Option<BookIndex>, IndexError> {
    let lock = match File::open(dir.join("LOCK")) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    lock.lock_shared()?;
    let Some(meta) = current(dir)? else {
        return Ok(None);
    };
    if meta.version != INDEX_SCHEMA_VERSION {
        return Ok(None);
    }
    load(&dir.join(meta.generation).join("data"), meta.book).map(Some)
}

pub(super) fn create(
    dir: &Path,
    book: BookId,
    pages: impl IntoIterator<Item = Result<PageInput, PageSourceError>>,
    total: usize,
    progress: Progress<'_>,
) -> Result<BookIndex, IndexError> {
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp = TempDir::with_prefix_in(".chimera-", parent)?;
    let (schema, fields) = schema();
    {
        // 逐页校验高频词时直接访问映射的文档块，避免反复解压。
        let settings = tantivy::IndexSettings {
            docstore_compression: tantivy::store::Compressor::None,
            ..Default::default()
        };
        let index = Index::builder()
            .schema(schema)
            .settings(settings)
            .create_in_dir(tmp.path())
            .map_err(corrupt)?;
        index.tokenizers().register("words", Analyzer::Words);
        index.tokenizers().register("singles", Analyzer::Singles);
        index.tokenizers().register("both", Analyzer::Both);
        let mut writer = index
            .writer_with_num_threads(2, 64_000_000)
            .map_err(corrupt)?;
        for (i, page) in pages.into_iter().enumerate() {
            writer
                .add_document(fields.document(&book, page?)?)
                .map_err(corrupt)?;
            progress(i + 1, total);
        }
        writer.commit().map_err(corrupt)?;
        writer.wait_merging_threads().map_err(corrupt)?;
    }
    // 各平台均不能用 rename 覆盖非空目录。以 CURRENT 的原子替换作为唯一发布点，
    // 读者持共享锁直到取得完整快照。新一代在发布前的任何错误都由 TempDir 回收。
    fs::create_dir_all(dir)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("LOCK"))?;
    lock.lock()?;
    let old = current(dir).ok().flatten();
    let generation = tempfile::Builder::new()
        .prefix("gen-")
        .rand_bytes(16)
        .tempdir_in(dir)?;
    let dest = generation.path().join("data");
    fs::rename(tmp.path(), &dest)?;
    let _ = tmp.keep();
    let index = load(&dest, book.clone())?;
    let meta = Current {
        version: INDEX_SCHEMA_VERSION,
        book,
        generation: generation
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| corrupt("无效目录名"))?
            .to_owned(),
    };
    let mut pointer = NamedTempFile::new_in(dir)?;
    pointer.write_all(&serde_json::to_vec(&meta).map_err(corrupt)?)?;
    pointer.as_file().sync_all()?;
    pointer.persist(dir.join("CURRENT")).map_err(|e| e.error)?;
    let _ = generation.keep();
    if let Some(previous) = old {
        let _ = fs::remove_dir_all(dir.join(previous.generation));
    }
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_mismatch_requests_rebuild() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("index");
        BookIndex::create(&dir, BookId::from_content(b""), [], 0, &|_, _| {}).unwrap();
        let mut meta = current(&dir).unwrap().unwrap();
        meta.version += 1;
        fs::write(dir.join("CURRENT"), serde_json::to_vec(&meta).unwrap()).unwrap();
        assert!(BookIndex::open(&dir).unwrap().is_none());
    }
}
