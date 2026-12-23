//! Reads and writes in our own process that fail instead of crashing on a bad address.

use hudhook::windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use hudhook::windows::Win32::System::Threading::GetCurrentProcess;
use std::mem::MaybeUninit;

/// Plain values for which every bit pattern is valid.
pub trait Plain: Copy {}
impl Plain for u8 {}
impl Plain for u16 {}
impl Plain for i32 {}
impl Plain for u32 {}
impl Plain for u64 {}
impl Plain for usize {}
impl<T: Plain, const N: usize> Plain for [T; N] {}

pub fn read<T: Plain>(address: usize) -> Option<T> {
    if address < 0x10000 {
        return None;
    }
    let mut value = MaybeUninit::<T>::uninit();
    // SAFETY: the kernel checks the source range, and `value` has room for exactly one T.
    unsafe {
        ReadProcessMemory(GetCurrentProcess(), address as *const _, value.as_mut_ptr().cast(), size_of::<T>(), None)
            .ok()?;
        Some(value.assume_init())
    }
}

/// Follows a pointer. `None` if it cannot be read or is null.
pub fn pointer(address: usize) -> Option<usize> {
    read::<usize>(address).filter(|&p| p != 0)
}

pub fn write(address: usize, bytes: &[u8]) -> bool {
    // SAFETY: the kernel checks the target range.
    unsafe {
        WriteProcessMemory(GetCurrentProcess(), address as *const _, bytes.as_ptr().cast(), bytes.len(), None).is_ok()
    }
}
