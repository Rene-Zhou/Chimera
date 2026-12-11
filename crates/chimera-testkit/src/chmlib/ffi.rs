//! vendored chmlib 的 ABI 及句柄所有权。

use std::ffi::{CStr, c_char, c_int, c_void};
use std::io;
use std::path::Path;
use std::ptr::NonNull;

use chimera_chm::{ChmError, Entry, Limits, Result};

use super::entry_from_raw;

const CHM_MAX_PATHLEN: usize = 512;
const CHM_ENUMERATE_ALL: c_int = 31;
const CHM_ENUMERATOR_FAILURE: c_int = 0;
const CHM_ENUMERATOR_CONTINUE: c_int = 1;

// Sources/CChmlib/include/chm_lib.h 中的 chmUnitInfo。
#[repr(C)]
struct UnitInfo {
    start: u64,
    length: u64,
    space: c_int,
    flags: c_int,
    path: [c_char; CHM_MAX_PATHLEN + 1],
}

type Enumerator = extern "C" fn(*mut c_void, *mut UnitInfo, *mut c_void) -> c_int;

unsafe extern "C" {
    #[cfg(not(windows))]
    fn chm_open(path: *const c_char) -> *mut c_void;
    #[cfg(windows)]
    fn chm_open(path: *const u16) -> *mut c_void;
    fn chm_close(handle: *mut c_void);
    fn chm_enumerate(
        handle: *mut c_void,
        what: c_int,
        callback: Enumerator,
        context: *mut c_void,
    ) -> c_int;
    fn chm_retrieve_object(
        handle: *mut c_void,
        unit: *mut UnitInfo,
        buffer: *mut u8,
        start: u64,
        length: i64,
    ) -> i64;
}

pub(super) struct Handle(NonNull<c_void>);

// SAFETY: chmlib 句柄独占持有文件和解压状态，没有线程亲和性。句柄的方法需要 &mut self，
// ChmlibReader 将共享访问串行化，只有唯一所有者会关闭句柄。
unsafe impl Send for Handle {}

impl Handle {
    pub(super) fn open(path: &Path) -> Result<Self> {
        #[cfg(not(windows))]
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStrExt;
            let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
            if wide.contains(&0) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "路径含 NUL").into());
            }
            wide.push(0);
            wide
        };

        // SAFETY: name 按对应 ABI 保持 NUL 终止，chm_open 只在调用期间访问它。
        let handle = unsafe { chm_open(name.as_ptr()) };
        NonNull::new(handle).map(Self).ok_or(ChmError::Corrupt {
            what: "chmlib open",
            offset: None,
        })
    }

    pub(super) fn entries(&mut self, lcid: u32) -> Result<Vec<Entry>> {
        let mut state = Enumeration {
            entries: Vec::new(),
            lcid,
            raw_path_bytes: 0,
            limits: Limits::default(),
            error: None,
        };
        // SAFETY: state 与句柄均独占借用。C 同步调用 collect_entry 且不保留 context。
        let status = unsafe {
            chm_enumerate(
                self.0.as_ptr(),
                CHM_ENUMERATE_ALL,
                collect_entry,
                std::ptr::from_mut(&mut state).cast(),
            )
        };
        if let Some(error) = state.error {
            return Err(error);
        }
        if status == 0 {
            return Err(ChmError::Corrupt {
                what: "chmlib enumeration",
                offset: None,
            });
        }
        Ok(state.entries)
    }

    pub(super) fn read(
        &mut self,
        entry: &Entry,
        space: c_int,
        start: u64,
        length: u64,
    ) -> Result<Vec<u8>> {
        // 调用方已验证 section、区间及分配上限。
        let mut buffer = vec![0; length as usize];
        let mut unit = UnitInfo {
            start: entry.offset,
            length: entry.length,
            space,
            flags: 0,
            path: [0; CHM_MAX_PATHLEN + 1],
        };
        // SAFETY: 句柄独占借用，unit 是当前容器中已验证的条目。
        // C 只使用 unit 的节、偏移和长度，最多向已分配的 buffer 写入 length 字节。
        let read = unsafe {
            chm_retrieve_object(
                self.0.as_ptr(),
                &mut unit,
                buffer.as_mut_ptr(),
                start,
                length as i64,
            )
        };
        if read != length as i64 {
            return Err(ChmError::Corrupt {
                what: "chmlib short read",
                offset: None,
            });
        }
        Ok(buffer)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: 非空句柄来自 chm_open，由当前 Handle 独占所有，只释放一次。
        unsafe { chm_close(self.0.as_ptr()) };
    }
}

struct Enumeration {
    entries: Vec<Entry>,
    lcid: u32,
    raw_path_bytes: u64,
    limits: Limits,
    error: Option<ChmError>,
}

extern "C" fn collect_entry(
    _handle: *mut c_void,
    unit: *mut UnitInfo,
    context: *mut c_void,
) -> c_int {
    // SAFETY: chm_enumerate 同步回传本次调用提供的 context。
    let state = unsafe { &mut *context.cast::<Enumeration>() };
    // SAFETY: C 写入了这三个标量以及以 NUL 结尾的路径。路径缓冲区的尾部
    // 可能未初始化，因此只读取终止符之前的字节，不借用整个 chmUnitInfo。
    let (raw_path, space, start, length) = unsafe {
        (
            CStr::from_ptr((&raw const (*unit).path).cast()).to_bytes(),
            (*unit).space as u32,
            (*unit).start,
            (*unit).length,
        )
    };
    if state.entries.len() as u64 >= state.limits.max_entries {
        state.error = Some(ChmError::LimitExceeded {
            what: "chmlib entry count",
            limit: state.limits.max_entries,
        });
        return CHM_ENUMERATOR_FAILURE;
    }
    state.raw_path_bytes += raw_path.len() as u64;
    if state.raw_path_bytes > state.limits.max_total_path_bytes {
        state.error = Some(ChmError::LimitExceeded {
            what: "chmlib path bytes",
            limit: state.limits.max_total_path_bytes,
        });
        return CHM_ENUMERATOR_FAILURE;
    }

    state.entries.push(entry_from_raw(
        raw_path.into(),
        space,
        start,
        length,
        state.lcid,
    ));
    CHM_ENUMERATOR_CONTINUE
}
