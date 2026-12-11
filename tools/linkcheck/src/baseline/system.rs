//! 临时检查 `#SYSTEM` 的记录边界，由 WP1.2 的元数据解析接替。

use chimera_chm::ContainerRead;

#[derive(Clone, Copy)]
pub(crate) enum System {
    Readable { lcid: Option<u32> },
    Absent,
    Invalid,
}

pub(crate) fn read_system(container: &dyn ContainerRead) -> System {
    let Some(entry) = container.entry("/#SYSTEM") else {
        return System::Absent;
    };
    let Ok(bytes) = container.read(entry) else {
        return System::Invalid;
    };
    parse(&bytes)
}

fn parse(bytes: &[u8]) -> System {
    let Some((_, mut records)) = bytes.split_at_checked(4) else {
        return System::Invalid;
    };
    let mut lcid = None;
    while !records.is_empty() {
        let [code_lo, code_hi, len_lo, len_hi, body @ ..] = records else {
            return System::Invalid;
        };
        let len = usize::from(u16::from_le_bytes([*len_lo, *len_hi]));
        let Some((value, remaining)) = body.split_at_checked(len) else {
            return System::Invalid;
        };
        if u16::from_le_bytes([*code_lo, *code_hi]) == 4 && lcid.is_none() {
            let [a, b, c, d, ..] = value else {
                return System::Invalid;
            };
            lcid = Some(u32::from_le_bytes([*a, *b, *c, *d]));
        }
        records = remaining;
    }
    System::Readable { lcid }
}
