//! 随机读取的数据源。
//!
//! CHM 解析只需要"按偏移读取定长字节"。抽象成 trait 后，桌面端用文件，
//! Android 可以用 `ParcelFileDescriptor` 包装的 fd，测试可以用内存字节。

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Arc;

/// 可按偏移并发读取的数据源。实现必须是线程安全的（多个读取可以同时进行）。
pub trait RandomAccess: Send + Sync {
    /// 数据总长度（字节）。
    fn len(&self) -> u64;

    /// 数据是否为空。
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 从 `offset` 开始读满 `buf`。越界或读不满时返回 [`io::ErrorKind::UnexpectedEof`]。
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
}

/// 内存中的字节数据源（测试、小文件、已复制到内存的书）。
#[derive(Debug, Clone)]
pub struct BytesSource(Arc<[u8]>);

impl BytesSource {
    /// 用字节创建数据源。
    pub fn new(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self(bytes.into())
    }
}

impl RandomAccess for BytesSource {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let eof = || io::Error::from(io::ErrorKind::UnexpectedEof);
        let start = usize::try_from(offset).map_err(|_| eof())?;
        let end = start.checked_add(buf.len()).ok_or_else(eof)?;
        let src = self.0.get(start..end).ok_or_else(eof)?;
        buf.copy_from_slice(src);
        Ok(())
    }
}

/// 基于文件的数据源，使用定位读取（不移动共享的文件游标，因此可以并发）。
#[derive(Debug)]
pub struct FileSource {
    file: File,
    len: u64,
}

impl FileSource {
    /// 以只读方式打开文件。
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }
}

impl RandomAccess for FileSource {
    fn len(&self) -> u64 {
        self.len
    }

    #[cfg(unix)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        self.file.read_exact_at(buf, offset)
    }

    #[cfg(windows)]
    fn read_at(&self, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
        use std::os::windows::fs::FileExt;
        while !buf.is_empty() {
            match self.file.seek_read(buf, offset) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    buf = &mut buf[n..];
                    offset += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_source_reads_and_rejects_out_of_range() {
        let src = BytesSource::new(b"ITSF0123".to_vec());
        let mut buf = [0u8; 4];
        src.read_at(0, &mut buf).unwrap();
        assert_eq!(&buf, b"ITSF");
        src.read_at(4, &mut buf).unwrap();
        assert_eq!(&buf, b"0123");
        assert_eq!(
            src.read_at(5, &mut buf).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(
            src.read_at(u64::MAX, &mut buf).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn file_source_reads_at_offset() {
        let dir = std::env::temp_dir().join(format!("chimera-src-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.bin");
        std::fs::write(&path, b"hello world").unwrap();
        let src = FileSource::open(&path).unwrap();
        assert_eq!(src.len(), 11);
        let mut buf = [0u8; 5];
        src.read_at(6, &mut buf).unwrap();
        assert_eq!(&buf, b"world");
        assert!(src.read_at(8, &mut buf).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
