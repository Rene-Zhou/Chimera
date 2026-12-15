//! 仅在索引未命中时使用的文件副本。写入第一块书籍数据前即安排回收。

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chimera_chm::RandomAccess;
use chimera_locator::BookId;

use super::copy_and_hash;

pub(super) struct Snapshot {
    file: Mutex<Option<File>>,
    len: u64,
}

impl Snapshot {
    pub(super) fn capture(
        root: &Path,
        source: &dyn RandomAccess,
        expected: &BookId,
    ) -> anyhow::Result<Arc<Self>> {
        let mut file = temporary_file(root)?;
        // 按打开时的长度分块复制，追加不会扩大副本。哈希与写入共用同一块字节。
        let id = copy_and_hash(source, &mut file)?;
        anyhow::ensure!(&id == expected, "The source changed while copying the book");
        Ok(Arc::new(Self {
            file: Mutex::new(Some(file)),
            len: source.len(),
        }))
    }

    pub(super) fn check_reads(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.file.lock().is_ok_and(|file| file.is_some()),
            "Cannot read the index source snapshot"
        );
        Ok(())
    }
}

impl RandomAccess for Snapshot {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let failed = || io::Error::other("Cannot read the index source snapshot");
        let mut guard = self.file.lock().map_err(|_| failed())?;
        let file = guard.as_mut().ok_or_else(failed)?;
        let result = file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(buf));
        if result.is_err() {
            *guard = None;
        }
        result
    }
}

fn temporary_file(root: &Path) -> io::Result<File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options.create_new(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        options
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    }
    for _ in 0..32 {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!(".chimera-source-{}-{serial}", std::process::id()));
        match options.open(&path) {
            Ok(file) => {
                #[cfg(unix)]
                std::fs::remove_file(path)?;
                return Ok(file);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Cannot reserve a source snapshot",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_rejects_one_different_block_even_when_the_source_reverts() {
        const BLOCK: usize = 64 * 1024;
        struct ChangingSource {
            original: Vec<u8>,
            reads: AtomicU64,
        }
        impl RandomAccess for ChangingSource {
            fn len(&self) -> u64 {
                self.original.len() as u64
            }

            fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
                assert!(buf.len() <= BLOCK);
                let start = offset as usize;
                buf.copy_from_slice(&self.original[start..start + buf.len()]);
                if self.reads.fetch_add(1, Ordering::Relaxed) == 1 {
                    buf[0] ^= 1;
                }
                Ok(())
            }
        }

        let root = tempfile::tempdir().unwrap();
        let mut original =
            include_bytes!("../../../../fixtures/chm-built/chmcmd/basic-utf8.chm").to_vec();
        original.resize(2 * BLOCK + 17, 0);
        let expected = BookId::from_content(&original);
        let source = ChangingSource {
            original,
            reads: AtomicU64::new(0),
        };
        assert!(Snapshot::capture(root.path(), &source, &expected).is_err());
        assert_eq!(source.reads.load(Ordering::Relaxed), 3);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        let snapshot = Snapshot::capture(root.path(), &source, &expected).unwrap();
        assert_eq!(
            super::super::hash_source(snapshot.as_ref()).unwrap(),
            expected
        );
    }
}
