//! 在发布锁内先核对全部代，再撤销指针并逐代清理。
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{
    BookId, Current, IndexError, PinnedDir, cache_directory, checked, corrupt, current,
    is_generation, read_json, read_marker, sync_dir, verify_child,
};

impl PinnedDir {
    fn child(&self, name: &str) -> Result<PathBuf, IndexError> {
        self.verify()?;
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let anchor = PathBuf::from(format!("/proc/self/fd/{}", self.handle.as_raw_fd()));
            if anchor.canonicalize()? != self.path {
                return Err(corrupt("索引目录句柄已改变"));
            }
            Ok(anchor.join(name))
        }
        #[cfg(not(target_os = "linux"))]
        Ok(self.path.join(name))
    }

    fn unlink(&self, name: &str) -> Result<(), IndexError> {
        let path = self.child(name)?;
        if !checked(&path, false)? {
            return Err(corrupt("索引文件已改变"));
        }
        fs::remove_file(path)?;
        Ok(())
    }

    fn remove_empty(self, parent: &Self) -> Result<(), IndexError> {
        self.verify()?;
        verify_child(&parent.path, &self.path)?;
        let name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| corrupt("无法确认索引目录名"))?;
        let path = parent.child(name)?;
        drop(self.handle);
        match fs::remove_dir(path) {
            Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => Ok(()),
            result => Ok(result?),
        }
    }
}

const COMPONENTS: [&str; 6] = ["fast", "fieldnorm", "idx", "pos", "store", "term"];

fn segment_file(name: &str) -> bool {
    name.split_once('.').is_some_and(|(id, extension)| {
        id.len() == 32
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && COMPONENTS.contains(&extension)
    })
}

fn segment_ids(path: &Path) -> Result<BTreeSet<String>, IndexError> {
    #[derive(Deserialize)]
    struct Metadata {
        segments: Vec<Segment>,
    }
    #[derive(Deserialize)]
    struct Segment {
        segment_id: tantivy::index::SegmentId,
    }
    let metadata: Metadata = read_json(path, 8 * 1024 * 1024)?;
    Ok(metadata
        .segments
        .into_iter()
        .map(|s| s.segment_id.uuid_string())
        .collect())
}

// 只从已核对的段号生成文件名。清单中多出的条目不能扩大删除范围。
fn expected_files(marker: &Current, data: &Path) -> Result<Option<BTreeSet<String>>, IndexError> {
    let meta = data.join("meta.json");
    let disk = checked(&meta, false)?
        .then(|| segment_ids(&meta))
        .transpose()?;
    if let (Some(recorded), Some(actual)) = (&marker.segments, &disk)
        && recorded != actual
    {
        return Err(corrupt("索引分段与发布记录不符"));
    }
    let Some(segments) = marker.segments.as_ref().or(disk.as_ref()) else {
        return Ok(None);
    };
    let mut names = BTreeSet::from([String::from("meta.json")]);
    for id in segments {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(corrupt("无效的索引段号"));
        }
        for ext in COMPONENTS {
            names.insert(format!("{id}.{ext}"));
        }
    }
    Ok(Some(names))
}

pub(super) struct GenerationFiles<'a> {
    directory: &'a PinnedDir,
    generation: PinnedDir,
    data: Option<PinnedDir>,
    files: Vec<String>,
    manifest: bool,
    cleaned: bool,
}

impl<'a> GenerationFiles<'a> {
    // COMPLETE 证明这一代属于目标书；Tantivy 清单和文件名格式必须同时匹配。
    // CLEANED 只允许收尾，不能再凭该标记删除任何数据文件。
    pub(super) fn inspect(
        directory: &'a PinnedDir,
        path: &Path,
        owner: &BookId,
        active: Option<&Current>,
    ) -> Result<Option<Self>, IndexError> {
        if !checked(path, true)? {
            return Ok(None);
        }
        directory.verify()?;
        verify_child(&directory.path, path)?;
        let generation = PinnedDir::open(path)?;
        let complete = read_marker(&path.join("COMPLETE"))?;
        let cleaned = read_marker(&path.join("CLEANED"))?;
        let (marker, cleaned) = match (complete, cleaned) {
            (Some(marker), None) => (marker, false),
            (None, _) if active.is_some() => return Err(corrupt("当前代缺少完成标记")),
            (None, Some(marker)) => (marker, true),
            (None, None) => {
                if has_index_data(path)? {
                    return Err(corrupt("残留索引缺少归属标记"));
                }
                return Ok(None);
            }
            (Some(_), Some(_)) => return Err(corrupt("索引清理标记冲突")),
        };
        if marker.book != *owner
            || path.file_name().and_then(|n| n.to_str()) != Some(&marker.generation)
            || active.is_some_and(|meta| meta != &marker)
        {
            return Err(corrupt("索引归属或完成标记不符"));
        }
        let mut files = Vec::new();
        let mut manifest = false;
        let data = path.join("data");
        let data = if checked(&data, true)? {
            verify_child(path, &data)?;
            let pinned = PinnedDir::open(&data)?;
            let file = data.join(".managed.json");
            let expected = expected_files(&marker, &data)?;
            if checked(&file, false)? {
                let names: BTreeSet<String> = read_json(&file, 8 * 1024 * 1024)?;
                if !names.contains("meta.json")
                    || expected
                        .as_ref()
                        .is_some_and(|required| !required.is_subset(&names))
                {
                    return Err(corrupt("索引文件清单不完整，清理未完成"));
                }
                manifest = true;
            } else if active.is_some() {
                return Err(corrupt("当前代缺少文件清单"));
            }
            for entry in fs::read_dir(&data)? {
                let entry = entry?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let lock = matches!(name, ".tantivy-meta.lock" | ".tantivy-writer.lock");
                let known = expected.as_ref().is_some_and(|names| names.contains(name));
                if !(lock || known) {
                    if !cleaned && expected.is_none() && segment_file(name) {
                        return Err(corrupt("缺少索引分段记录，清理未完成"));
                    }
                    continue;
                }
                if cleaned || !manifest || expected.is_none() {
                    return Err(corrupt("残留索引文件无法核对，清理未完成"));
                }
                if !checked(&entry.path(), false)? {
                    return Err(corrupt("索引文件已改变"));
                }
                files.push(name.to_owned());
            }
            // 旧代只有 meta.json 能独立证明分段归属，保留到所有分段均已删完。
            files.sort_by_key(|file| file.ends_with("meta.json"));
            Some(pinned)
        } else if active.is_some() {
            return Err(corrupt("当前代缺少数据目录"));
        } else {
            None
        };
        Ok(Some(Self {
            directory,
            generation,
            data,
            files,
            manifest,
            cleaned,
        }))
    }

    pub(super) fn remove(self) -> Result<(), IndexError> {
        self.directory.verify()?;
        self.generation.verify()?;
        if let Some(data) = &self.data {
            for name in &self.files {
                data.unlink(name)?;
            }
            if self.manifest {
                sync_dir(&data.path)?;
            }
        }
        // 先留存已清完自有数据的凭据，再删清单。中断后只需凭 CLEANED 收尾。
        if !self.cleaned {
            let complete = self.generation.child("COMPLETE")?;
            let cleaned = self.generation.child("CLEANED")?;
            if !checked(&complete, false)? || checked(&cleaned, false)? {
                return Err(corrupt("索引清理标记已改变"));
            }
            fs::rename(complete, cleaned)?;
            sync_dir(&self.generation.path)?;
        }
        if let Some(data) = self.data {
            if self.manifest {
                data.unlink(".managed.json")?;
            }
            data.remove_empty(&self.generation)?;
        }
        self.generation.unlink("CLEANED")?;
        self.generation.remove_empty(self.directory)
    }
}

fn has_index_data(path: &Path) -> Result<bool, IndexError> {
    let data = path.join("data");
    Ok(checked(&data, true)?
        && (checked(&data.join(".managed.json"), false)?
            || checked(&data.join("meta.json"), false)?))
}

pub(super) fn remove_cached(root: &Path, book: &BookId) -> Result<(), IndexError> {
    let Some(dir) = cache_directory(root, book, false)? else {
        return Ok(());
    };
    let directory = PinnedDir::open(&dir)?;
    // 不删除锁文件或其父目录，避免排队中的发布者与新进程锁住不同 inode。
    let lock = dir.join("LOCK");
    if !checked(&lock, false)? {
        if checked(&dir.join("CURRENT"), false)? {
            return Err(corrupt("索引缺少发布锁"));
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_name().to_str().is_some_and(is_generation)
                && checked(&entry.path(), true)?
                && (checked(&entry.path().join("COMPLETE"), false)?
                    || checked(&entry.path().join("CLEANED"), false)?
                    || has_index_data(&entry.path())?)
            {
                return Err(corrupt("残留索引缺少发布锁"));
            }
        }
        return Ok(());
    }
    let lock = File::options().read(true).write(true).open(lock)?;
    lock.try_lock().map_err(std::io::Error::from)?;
    let users = dir.join("USERS");
    let _users = if checked(&users, false)? {
        let file = File::options().read(true).write(true).open(users)?;
        file.try_lock().map_err(std::io::Error::from)?;
        Some(file)
    } else {
        None
    };
    let current = current(&dir)?;
    if current.as_ref().is_some_and(|meta| &meta.book != book) {
        return Err(corrupt("索引指针属于其他书"));
    }
    let mut generations = Vec::new();
    let mut found_current = false;
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| is_generation(name)) else {
            continue;
        };
        let active = current.as_ref().filter(|meta| meta.generation == name);
        if let Some(files) = GenerationFiles::inspect(&directory, &entry.path(), book, active)? {
            found_current |= active.is_some();
            generations.push(files);
        }
    }
    // 先撤销可见性，再删除各代。中途失败后即使 CURRENT 已消失，也会重试余下的完整代。
    if cache_directory(root, book, false)?.as_ref() != Some(&dir)
        || read_marker(&dir.join("CURRENT"))? != current
    {
        return Err(corrupt("缓存位置或索引指针已改变，清理未完成"));
    }
    directory.verify()?;
    if current.is_some() {
        if !found_current {
            return Err(corrupt("当前索引代无法核对，清理未完成"));
        }
        directory.unlink("CURRENT")?;
        sync_dir(&dir)?;
    }
    for generation in generations {
        generation.remove()?;
    }
    sync_dir(&dir)?;
    Ok(())
}
