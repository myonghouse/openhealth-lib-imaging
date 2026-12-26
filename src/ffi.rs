use std::ffi::{c_char, CStr, CString};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice,
};

use super::Imaging;

#[no_mangle]
pub extern "C" fn oh_imaging_new() -> *mut Imaging {
    Box::into_raw(Box::new(Imaging::new()))
}

/// # Safety
/// Pass a live handle from `oh_imaging_new` exactly once, or null.
#[no_mangle]
pub unsafe extern "C" fn oh_imaging_free(handle: *mut Imaging) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

/// # Safety
/// Serialize access to a live handle. Provide a NUL-terminated command, a readable
/// byte range and valid non-overlapping output pointers for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn oh_imaging_execute(
    handle: *mut Imaging,
    command: *const c_char,
    bytes: *const u8,
    len: usize,
    out_len: *mut usize,
    error: *mut *mut c_char,
) -> *mut u8 {
    if handle.is_null()
        || command.is_null()
        || out_len.is_null()
        || error.is_null()
        || (len != 0 && bytes.is_null())
        || len > isize::MAX as usize
    {
        return ptr::null_mut();
    }
    *out_len = 0;
    *error = ptr::null_mut();
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(request) = CStr::from_ptr(command).to_str() else {
            return ptr::null_mut();
        };
        let data = if len == 0 {
            &[]
        } else {
            slice::from_raw_parts(bytes, len)
        };
        match (*handle).execute(request, data) {
            Ok(v) => {
                *out_len = v.len();
                Box::into_raw(v.into_boxed_slice()) as *mut u8
            }
            Err(code) => {
                *error = CString::new(code).map_or(ptr::null_mut(), CString::into_raw);
                ptr::null_mut()
            }
        }
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// Return a buffer from `oh_imaging_execute` once with its original byte count.
#[no_mangle]
pub unsafe extern "C" fn oh_buffer_free(data: *mut u8, len: usize) {
    if !data.is_null() {
        drop(Box::from_raw(ptr::slice_from_raw_parts_mut(data, len)))
    }
}
/// # Safety
/// Return an error from `oh_imaging_execute` once, or pass null.
#[no_mangle]
pub unsafe extern "C" fn oh_imaging_error_free(result: *mut c_char) {
    if !result.is_null() {
        drop(CString::from_raw(result));
    }
}
