use std::ffi::{CStr, CString};
use std::io::Read;

use mupdf_sys::*;

use crate::{context, Buffer, Error};

/// Zip arşivi (ör. `.docx`); yalnız okunur.
#[derive(Debug)]
pub struct Archive {
    inner: *mut fz_archive,
}

impl Archive {
    pub fn open(path: &str) -> Result<Self, Error> {
        let c_path = CString::new(path)?;
        unsafe { ffi_try!(mupdf_open_archive(context(), c_path.as_ptr())) }.map(|inner| Self { inner })
    }

    pub fn names(&self) -> Result<Vec<String>, Error> {
        let count = unsafe { ffi_try!(mupdf_count_archive_entries(context(), self.inner)) }?;
        let mut names = Vec::new();
        for i in 0..count {
            let name = unsafe { ffi_try!(mupdf_list_archive_entry(context(), self.inner, i)) }?;
            if !name.is_null() {
                names.push(unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned());
            }
        }
        Ok(names)
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>, Error> {
        let c_name = CString::new(name)?;
        let inner = unsafe { ffi_try!(mupdf_read_archive_entry(context(), self.inner, c_name.as_ptr())) }?;
        let mut bytes = Vec::new();
        unsafe { Buffer::from_raw(inner) }.read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

impl Drop for Archive {
    fn drop(&mut self) {
        unsafe { fz_drop_archive(context(), self.inner) };
    }
}
