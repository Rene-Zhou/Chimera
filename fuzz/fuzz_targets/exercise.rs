//! 两种驱动共用同一条路径。只调用纯 Rust 读取器。
use std::sync::Arc;

use chimera_chm::{BytesSource, Container, ContainerRead, Limits};

pub fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

pub fn run(data: &[u8]) -> bool {
    let mut limits = Limits::default();
    limits.max_entries = 4096;
    limits.max_directory_chunks = 256;
    limits.max_total_path_bytes = 1024 * 1024;
    limits.max_entry_length = 4 * 1024 * 1024;
    limits.max_uncompressed_length = 8 * 1024 * 1024;
    limits.max_reset_table_entries = 257;
    limits.cache_blocks = 8;
    let Ok(book) = Container::open(Arc::new(BytesSource::new(data)), limits) else {
        return false;
    };
    // 防止大量重叠条目令单次变异超时。
    if book.entries().iter().map(|e| e.length).sum::<u64>() > 16 * 1024 * 1024 {
        return false;
    }
    let mut seed = data
        .iter()
        .fold(1u64, |s, b| s.rotate_left(5) ^ u64::from(*b))
        | 1;
    for e in book.entries() {
        let start = next(&mut seed) % (e.length + 1);
        let end = start + next(&mut seed) % (e.length + 2 - start);
        let part = book.read_range(e, start..end);
        if let Ok(bytes) = book.read(e) {
            assert_eq!(bytes.len() as u64, e.length);
            assert!(part.is_ok_and(|p| p == bytes[start as usize..end.min(e.length) as usize]));
        }
    }
    true
}
