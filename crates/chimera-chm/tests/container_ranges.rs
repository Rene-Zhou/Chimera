//! 在 A 层样本头部上构建多 reset 的已知字节流，不依赖本地私有书。
use chimera_chm::{BytesSource, ChmError, Container, ContainerRead, Limits, RandomAccess};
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
    let mut data = fs::read(fixtures_dir().join("chm-built/chmcmd/basic-utf8.chm")).unwrap();
    let base = u64::from_le_bytes(data[0x58..0x60].try_into().unwrap()) as usize;
    data.truncate(base);
    let page = base - 4096;
    let mut rows = Vec::new();
    record(&mut rows, "/a", 1, 0, 2 * FRAME);
    record(&mut rows, "/b", 1, 2 * FRAME, FRAME);
    record(&mut rows, "/all", 1, 0, FRAMES * FRAME);
    record(&mut rows, "/end", 1, FRAMES * FRAME - 1, 1);
    record(&mut rows, &format!("{STORAGE}ControlData"), 0, 0, 28);
    for field in [6u32, u32::from_le_bytes(*b"LZXC"), 2, 2, 2, 1, 0] {
        data.extend_from_slice(&field.to_le_bytes());
    }
    let table = data.len();
    record(
        &mut rows,
        &format!("{STORAGE}{TABLE}"),
        0,
        table - base,
        40 + FRAMES * 8,
    );
    for field in [2, FRAMES as u32, 8, 40] {
        data.extend_from_slice(&field.to_le_bytes());
    }
    let compressed = FRAMES / 2 * STRIDE;
    for field in [FRAMES * FRAME, compressed, FRAME] {
        data.extend_from_slice(&(field as u64).to_le_bytes());
    }
    for i in 0..FRAMES {
        data.extend_from_slice(&((i / 2 * STRIDE + i % 2 * (FRAME + 16)) as u64).to_le_bytes());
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
    data[page + 20..base].fill(0);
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
        }
        self.source.read_at(offset, out)
    }
}

fn observed(blocks: usize) -> (Container, Arc<Observed>) {
    let sample = sample();
    let src = Arc::new(Observed {
        source: BytesSource::new(sample.data),
        content: sample.content as u64,
        calls: Mutex::default(),
    });
    let mut limits = Limits::default();
    limits.cache_blocks = blocks;
    let reader = Container::open(src.clone(), limits).unwrap();
    assert!(src.calls.lock().unwrap().is_empty());
    (reader, src)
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
    let reader =
        Container::open(Arc::new(BytesSource::new(sample.data)), Limits::default()).unwrap();
    assert_eq!(reader.read_path("/a").unwrap().len(), 2 * FRAME);
    assert_eq!(reader.read_path("/b").unwrap(), vec![2; FRAME]);
    let all = reader.entry("/all").unwrap();
    let start = 8 * FRAME as u64;
    assert!(matches!(
        reader.read_range(all, start..start + 1),
        Err(ChmError::Corrupt { .. })
    ));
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
