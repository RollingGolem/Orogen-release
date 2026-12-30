//! Files as memory.
use std::ffi::{c_int, c_void};
use std::{fs::File, io, ops::Deref, os::fd::AsRawFd, ptr, slice};

unsafe extern "C" {
    fn mmap(at: *mut c_void, bytes: usize, protection: c_int, flags: c_int, file: c_int, offset: i64) -> *mut c_void;
    fn munmap(at: *mut c_void, bytes: usize) -> c_int;
}
const PROT_READ: c_int = 1;
const MAP_PRIVATE: c_int = 2;

/// A file that is read where the system caches it. It must not shrink meanwhile.
pub struct Map { at: *const u8, bytes: usize }
unsafe impl Send for Map {}
unsafe impl Sync for Map {}

impl Map {
    pub fn open(path: &str) -> io::Result<Self> {
        let file = File::open(path)?;
        let bytes = file.metadata()?.len() as usize;
        if bytes == 0 { return Ok(Self { at: ptr::dangling(), bytes }); }
        let at = unsafe { mmap(ptr::null_mut(), bytes, PROT_READ, MAP_PRIVATE, file.as_raw_fd(), 0) };
        if at.addr() == usize::MAX { Err(io::Error::last_os_error()) } else { Ok(Self { at: at.cast(), bytes }) }
    }
}
impl Deref for Map {
    type Target = [u8];
    #[inline(always)]
    fn deref(&self) -> &[u8] { unsafe { slice::from_raw_parts(self.at, self.bytes) } }
}
impl Drop for Map {
    fn drop(&mut self) { if self.bytes > 0 { unsafe { munmap(self.at.cast_mut().cast(), self.bytes); } } }
}

/// Bytes as the records that they hold: plain numbers, for which any bytes will do.
#[inline]
pub fn typed<T: Copy>(bytes: &[u8]) -> &[T] {
    let (before, records, after) = unsafe { bytes.align_to::<T>() };
    assert!(before.is_empty() && after.is_empty(), "misplaced records");
    records
}
/// Records as their bytes. They must have no padding.
#[inline]
pub fn bytes<T: Copy>(records: &[T]) -> &[u8] { unsafe { slice::from_raw_parts(records.as_ptr().cast(), size_of_val(records)) } }
