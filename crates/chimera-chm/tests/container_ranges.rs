//! 在 A 层样本头部上构建多 reset 的已知字节流，不依赖本地私有书。
use chimera_chm::{BytesSource, Chm, ChmError, Container, ContainerRead, Limits, RandomAccess};
use chimera_testkit::fixtures_dir;
use std::fs;
use std::sync::{Arc, Mutex};

const FRAME: usize = 32768;
const FRAMES: usize = 12;
const STRIDE: usize = FRAME * 2 + 16;
const STORAGE: &str = "::DataSpace/Storage/MSCompressed/";
const TABLE: &str = "Transform/{7FC28940-9D31-11D0-9B27-00A0C91E9C7C}/InstanceData/ResetTable";

fn number(data: &mut Vec<u8>, n: usize) {
    if n >= 128 {
        number(data, n >> 7);
        *data.last_mut().unwrap() |= 128;
    }
    data.push((n & 127) as u8);
}

fn record(data: &mut Vec<u8>, name: &str, section: u8, offset: usize, length: usize) {
    number(data, name.len());
    data.extend_from_slice(name.as_bytes());
    data.push(section);
    number(data, offset);
    number(data, length);
}

struct Sample {
    data: Vec<u8>,
    content: usize,
    table: usize,
}

fn sample() -> Sample {
    variant(FRAMES * FRAME, 2, 65536, false, 0)
}

fn variant(logical: usize, version: u32, window: u32, marker: bool, trailing: usize) -> Sample {
    let mut data = fs::read(fixtures_dir().join("chm-built/chmcmd/basic-utf8.chm")).unwrap();
    let base = u64::from_le_bytes(data[0x58..0x60].try_into().unwrap()) as usize;
    data.truncate(base);
    let page = base - 4096;
    let mut rows = Vec::new();
    record(&mut rows, "/a", 1, 0, 2 * FRAME);
    record(&mut rows, "/b", 1, 2 * FRAME, FRAME);
    record(&mut rows, "/all", 1, 0, logical);
    record(&mut rows, "/end", 1, logical - 1, 1);
    record(&mut rows, &format!("{STORAGE}ControlData"), 0, 0, 28);
    let unit = if version == 1 { 1 } else { FRAME as u32 };
    for field in [
        6u32,
        u32::from_le_bytes(*b"LZXC"),
        version,
        window / unit,
        window / unit,
        1,
        0,
    ] {
        data.extend_from_slice(&field.to_le_bytes());
    }
    let table = data.len();
    let sixth = rows.len();
    let count = FRAMES + usize::from(marker);
    record(
        &mut rows,
        &format!("{STORAGE}{TABLE}"),
        0,
        table - base,
        40 + count * 8,
    );
    for field in [2, count as u32, 8, 40] {
        data.extend_from_slice(&field.to_le_bytes());
    }
    let compressed = FRAMES / 2 * STRIDE + trailing;
    for field in [logical, compressed, FRAME] {
        data.extend_from_slice(&(field as u64).to_le_bytes());
    }
    for i in 0..FRAMES {
        data.extend_from_slice(&((i / 2 * STRIDE + i % 2 * (FRAME + 16)) as u64).to_le_bytes());
    }
    if marker {
        data.extend_from_slice(&(compressed as u64).to_le_bytes());
    }
    let content = data.len();
    record(
        &mut rows,
        &format!("{STORAGE}Content"),
        0,
        content - base,
        compressed,
    );
    for i in 0..FRAMES {
        if i % 2 == 0 {
            // LZX 未压缩块，长度为 65536，R0/R1/R2 都为 1。奇数帧必须沿用解码状态。
            data.extend_from_slice(&[0x10, 0x30, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
        }
        data.resize(data.len() + FRAME, i as u8);
    }
    data.resize(data.len() + trailing, 0);
    data[page + 20..base].fill(0);
    // 第 6 条记录的偏移（hhc 的 quickref 约定）。
    data[base - 4..base - 2].copy_from_slice(&(sixth as u16).to_le_bytes());
    data[page + 20..page + 20 + rows.len()].copy_from_slice(&rows);
    data[page + 4..page + 8].copy_from_slice(&((4096 - 20 - rows.len()) as u32).to_le_bytes());
    data[base - 2..base].copy_from_slice(&7u16.to_le_bytes());
    let length = data.len() as u64;
    data[0x68..0x70].copy_from_slice(&length.to_le_bytes());
    Sample {
        data,
        content,
        table,
    }
}

struct Observed {
    source: BytesSource,
    content: u64,
    calls: Mutex<Vec<(u64, usize)>>,
    fail_batch: std::sync::atomic::AtomicBool,
}

impl RandomAccess for Observed {
    fn len(&self) -> u64 {
        self.source.len()
    }
    fn read_at(&self, offset: u64, out: &mut [u8]) -> std::io::Result<()> {
        if offset + out.len() as u64 > self.content {
            self.calls
                .lock()
                .unwrap()
                .push((offset - self.content, out.len()));
            if out.len() > 2 * FRAME && self.fail_batch.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(std::io::Error::other("模拟预取失败"));
            }
        }
        self.source.read_at(offset, out)
    }
}

fn observed(blocks: usize) -> (Container, Arc<Observed>) {
    let mut limits = Limits::default();
    limits.cache_blocks = blocks;
    observe(sample(), limits)
}

fn observe(sample: Sample, limits: Limits) -> (Container, Arc<Observed>) {
    let src = Arc::new(Observed {
        source: BytesSource::new(sample.data),
        content: sample.content as u64,
        calls: Mutex::default(),
        fail_batch: false.into(),
    });
    let reader = Container::open(src.clone(), limits).unwrap();
    assert!(src.calls.lock().unwrap().is_empty());
    (reader, src)
}

#[test]
fn clear_cache_releases_frames_and_decoder_without_invalidating_entries() {
    let (reader, src) = observed(32);
    let reader = Arc::new(reader);
    let book = Chm::from_container(reader.clone());
    let entry = reader.entry("/all").unwrap();
    let read = |range| reader.read_range(entry, range).unwrap();
    let first = read(0..10);
    assert_eq!(read(0..10), first);
    assert_eq!(src.calls.lock().unwrap().len(), 1);

    // 清理后第二帧不能续用第一帧留下的解码器，必须从 reset 处重新读取两帧。
    book.clear_cache();
    let boundary = FRAME as u64;
    assert_eq!(read(boundary..boundary + 2), [1, 1]);
    assert_eq!(src.calls.lock().unwrap().len(), 3);
    assert_eq!(read(0..10), first);
    assert_eq!(src.calls.lock().unwrap().len(), 3);

    reader.clear_cache();
    reader.clear_cache();
    assert_eq!(read(0..10), first);
    assert_eq!(read(0..10), first);
    assert_eq!(src.calls.lock().unwrap().len(), 4);
}

#[test]
fn range_only_decodes_from_its_own_reset_to_the_requested_frame() {
    let (reader, src) = observed(128);
    let entry = reader.entry("/all").unwrap();
    let boundary = 6 * FRAME as u64;
    assert_eq!(
        reader
            .read_range(entry, boundary - 2..boundary + 1)
            .unwrap(),
        [5, 5, 6]
    );
    assert_eq!(
        *src.calls.lock().unwrap(),
        [
            ((2 * STRIDE) as u64, FRAME + 16),
            ((2 * STRIDE + FRAME + 16) as u64, FRAME),
            ((3 * STRIDE) as u64, FRAME + 16),
        ]
    );
    assert_eq!(
        reader.read_range(entry, boundary..boundary + 1).unwrap(),
        [6]
    );
    assert_eq!(src.calls.lock().unwrap().len(), 3);
    assert_eq!(reader.read_path("/end").unwrap(), [11]);
}

#[test]
fn least_recently_used_frame_is_evicted_and_zero_disables_caching() {
    for (capacity, expected) in [(0, 6), (1, 6), (2, 4), (3, 3)] {
        let (reader, src) = observed(capacity);
        let entry = reader.entry("/all").unwrap();
        for frame in [0, 2, 0, 4, 0, 2] {
            let pos = frame * FRAME as u64;
            assert_eq!(
                reader.read_range(entry, pos..pos + 1).unwrap(),
                [frame as u8]
            );
        }
        assert_eq!(src.calls.lock().unwrap().len(), expected);
    }
    let (reader, src) = observed(0);
    let entry = reader.entry("/all").unwrap();
    for _ in 0..2 {
        reader.read_range(entry, 0..1).unwrap();
    }
    assert_eq!(src.calls.lock().unwrap().len(), 2);
}

#[test]
fn parallel_random_reads_share_cache_without_sharing_invalid_state() {
    let (reader, _) = observed(2);
    let entry = reader.entry("/all").unwrap();
    std::thread::scope(|scope| {
        for thread in 0..6 {
            let reader = &reader;
            scope.spawn(move || {
                for i in 0..48 {
                    let start = (thread * 7193 + i * 39679) % (FRAMES * FRAME);
                    let actual = reader
                        .read_range(entry, start as u64..start as u64 + 1031)
                        .unwrap();
                    assert_eq!(actual.len(), 1031.min(FRAMES * FRAME - start));
                    assert!(
                        actual
                            .iter()
                            .enumerate()
                            .all(|(j, &b)| b == ((start + j) / FRAME) as u8)
                    );
                }
            });
        }
    });
}

#[test]
fn corrupt_later_reset_does_not_break_read_ahead_or_other_intervals() {
    let mut sample = sample();
    let at = sample.content + STRIDE * 4;
    sample.data[at..at + 4].fill(0);
    let mut limits = Limits::default();
    limits.prefetch_workers = Some(2);
    let (reader, src) = observe(sample, limits);
    assert_eq!(reader.read_path("/a").unwrap().len(), 2 * FRAME);
    assert_eq!(reader.read_path("/b").unwrap(), vec![2; FRAME]);
    let all = reader.entry("/all").unwrap();
    let calls = src.calls.lock().unwrap().clone();
    assert_eq!(calls.last(), Some(&(STRIDE as u64, 5 * STRIDE)));
    assert_eq!(calls.len(), 3);
    assert_eq!(reader.read_path("/end").unwrap(), [11]);
    assert_eq!(src.calls.lock().unwrap().len(), 3);
    let start = 8 * FRAME as u64;
    assert!(matches!(
        reader.read_range(all, start..start + 1),
        Err(ChmError::Corrupt { .. })
    ));
    assert_eq!(
        src.calls.lock().unwrap()[3],
        ((4 * STRIDE) as u64, FRAME + 16)
    );
    assert_eq!(reader.read_path("/end").unwrap(), [11]);
}

#[test]
fn reset_offsets_must_increase_and_stay_in_content() {
    let sample = sample();
    for invalid in [0, 1, STRIDE, STRIDE + 2, usize::MAX] {
        let mut bytes = sample.data.clone();
        let at = sample.table + 48;
        bytes[at..at + 8].copy_from_slice(&(invalid as u64).to_le_bytes());
        assert!(matches!(
            Container::open(Arc::new(BytesSource::new(bytes)), Limits::default()),
            Err(ChmError::Corrupt { .. })
        ));
    }
}

#[test]
fn short_logical_tail_across_resets_with_both_tables_and_control_versions() {
    let logical = (FRAMES - 1) * FRAME + 17;
    let expected: Vec<_> = (0..logical).map(|p| (p / FRAME) as u8).collect();
    for marker in [false, true] {
        for (version, window) in [(1, 32768), (1, 131072), (2, 65536), (2, 2097152)] {
            let (book, _) = observe(
                variant(logical, version, window, marker, 0),
                Limits::default(),
            );
            let entry = book.entry("/all").unwrap();
            let first = FRAME + 23;
            assert_eq!(
                book.read_range(entry, first as u64..u64::MAX).unwrap(),
                expected[first..]
            );
            assert_eq!(book.read(entry).unwrap(), expected);
            assert_eq!(book.read_path("/end").unwrap(), [11]);
        }
    }
}

#[test]
fn overlong_lzx_block_and_trailing_uncompressed_words_are_rejected() {
    let mut oversized = sample();
    oversized.data[oversized.content + 2] = 0x20; // 65538 字节，跨过 reset 边界。
    let (book, _) = observe(oversized, Limits::default());
    assert!(matches!(
        book.read_path("/a"),
        Err(ChmError::Corrupt { .. })
    ));
    for marker in [false, true] {
        let (book, _) = observe(
            variant(FRAMES * FRAME, 2, 65536, marker, 2),
            Limits::default(),
        );
        assert!(matches!(
            book.read_path("/end"),
            Err(ChmError::Corrupt { .. })
        ));
    }
}

#[test]
fn reset_and_per_call_work_budgets_are_independent() {
    let mut sample = sample();
    let mut limits = Limits::default();
    limits.max_reset_frames = 1;
    assert!(matches!(
        Container::open(Arc::new(BytesSource::new(sample.data.as_slice())), limits),
        Err(ChmError::LimitExceeded { .. })
    ));
    let at = sample.table - 28 + 12;
    sample.data[at..at + 4].copy_from_slice(&131071u32.to_le_bytes());
    assert!(matches!(
        Container::open(Arc::new(BytesSource::new(sample.data)), Limits::default()),
        Err(ChmError::LimitExceeded { .. })
    ));
    for extra in [2 * FRAME - 2, 2 * FRAME - 1] {
        let mut limits = Limits::default();
        limits.max_extra_decode_bytes = extra as u64;
        let (book, src) = observe(variant(FRAMES * FRAME, 2, 65536, false, 0), limits);
        let result = book.read_path("/end");
        if extra == 2 * FRAME - 2 {
            assert!(matches!(result, Err(ChmError::LimitExceeded { .. })));
            assert!(src.calls.lock().unwrap().is_empty());
        } else {
            assert_eq!(result.unwrap(), [11]);
        }
    }
}

#[test]
fn speculative_decoding_respects_the_same_budget() {
    let mut limits = Limits::default();
    limits.max_extra_decode_bytes = 0;
    limits.prefetch_workers = Some(2);
    let (reader, src) = observe(sample(), limits);
    reader.read_path("/a").unwrap();
    assert_eq!(reader.read_path("/b").unwrap(), vec![2; FRAME]);
    assert_eq!(src.calls.lock().unwrap().len(), 3);
    assert_eq!(
        reader
            .read_range(reader.entry("/b").unwrap(), 1..2)
            .unwrap(),
        [2]
    );
    assert!(matches!(
        reader.read_path("/end"),
        Err(ChmError::LimitExceeded { .. })
    ));
}

struct BlockingSource {
    source: BytesSource,
    at: u64,
    entered: std::sync::mpsc::Sender<()>,
    resume: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl RandomAccess for BlockingSource {
    fn len(&self) -> u64 {
        self.source.len()
    }
    fn read_at(&self, offset: u64, out: &mut [u8]) -> std::io::Result<()> {
        if offset == self.at {
            self.entered.send(()).unwrap();
            self.resume
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
        }
        self.source.read_at(offset, out)
    }
}

#[test]
fn concurrent_reads_share_one_output_budget_without_holding_cache_across_io() {
    let sample = sample();
    let (entered, blocked) = std::sync::mpsc::channel();
    let (resume, wait) = std::sync::mpsc::channel();
    let src = Arc::new(BlockingSource {
        source: BytesSource::new(sample.data),
        at: sample.content as u64,
        entered,
        resume: Mutex::new(wait),
    });
    let mut limits = Limits::default();
    limits.max_concurrent_read_bytes = (2 * FRAME + 1) as u64;
    let book = Container::open(src, limits).unwrap();
    let control = book
        .entries()
        .iter()
        .find(|e| e.path.ends_with("/ControlData"))
        .unwrap();
    std::thread::scope(|scope| {
        let long = scope.spawn(|| book.read_path("/a"));
        blocked
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert!(matches!(
            book.read(control),
            Err(ChmError::LimitExceeded { .. })
        ));
        assert!(matches!(
            book.read_path("/b"),
            Err(ChmError::LimitExceeded { .. })
        ));
        assert_eq!(book.read_path("/end").unwrap(), [11]);
        resume.send(()).unwrap();
        assert_eq!(long.join().unwrap().unwrap().len(), 2 * FRAME);
    });
    assert_eq!(book.read(control).unwrap().len(), 28);
    assert_eq!(book.read_path("/b").unwrap().len(), FRAME);
}

#[test]
fn failed_prefetch_retries_only_the_requested_frame() {
    let mut limits = Limits::default();
    limits.prefetch_workers = Some(2);
    let (reader, src) = observe(sample(), limits);
    src.fail_batch
        .store(true, std::sync::atomic::Ordering::Relaxed);
    reader.read_path("/a").unwrap();
    assert_eq!(reader.read_path("/b").unwrap(), vec![2; FRAME]);
    assert_eq!(
        &src.calls.lock().unwrap()[2..],
        &[(STRIDE as u64, 5 * STRIDE), (STRIDE as u64, FRAME + 16)]
    );
}

#[test]
fn another_read_can_finish_while_a_batch_is_blocked() {
    let sample = sample();
    let (entered, blocked) = std::sync::mpsc::channel();
    let (resume, wait) = std::sync::mpsc::channel();
    let src = Arc::new(BlockingSource {
        source: BytesSource::new(sample.data),
        at: (sample.content + STRIDE) as u64,
        entered,
        resume: Mutex::new(wait),
    });
    let mut limits = Limits::default();
    limits.prefetch_workers = Some(2);
    let book = Container::open(src, limits).unwrap();
    book.read_path("/a").unwrap();
    std::thread::scope(|scope| {
        let next = scope.spawn(|| book.read_path("/b"));
        blocked
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert_eq!(book.read_path("/end").unwrap(), [11]);
        resume.send(()).unwrap();
        assert_eq!(next.join().unwrap().unwrap(), vec![2; FRAME]);
    });
    assert_eq!(book.read_path("/end").unwrap(), [11]);
}

#[test]
fn decode_errors_release_output_reservations() {
    let mut sample = sample();
    sample.data[sample.content..sample.content + 4].fill(0);
    let mut limits = Limits::default();
    limits.max_concurrent_read_bytes = (2 * FRAME) as u64;
    let (book, _) = observe(sample, limits);
    assert!(matches!(
        book.read_path("/a"),
        Err(ChmError::Corrupt { .. })
    ));
    assert_eq!(book.read_path("/b").unwrap(), vec![2; FRAME]);
}
