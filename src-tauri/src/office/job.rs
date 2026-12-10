//! Kapanınca içindeki bütün süreçleri öldüren Windows iş nesnesi.
use std::cell::RefCell;
use std::io;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

fn io_error(e: windows::core::Error) -> io::Error {
    io::Error::other(e)
}

/// İş nesnesi tutamağı ve (bekleme için) eklenen süreçlerin tutamakları.
pub struct KillJob(HANDLE, RefCell<Vec<HANDLE>>);

impl KillJob {
    pub fn new() -> io::Result<KillJob> {
        // SAFETY: adsız, varsayılan güvenlikli yeni nesne; tutamak KillJob'a aittir.
        let h = unsafe { CreateJobObjectW(None, None) }.map_err(io_error)?;
        let job = KillJob(h, RefCell::new(Vec::new()));
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: info, boyutuyla birlikte çağrı boyunca geçerlidir.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(io_error)?;
        Ok(job)
    }

    pub fn add_child(&self, c: &std::process::Child) -> io::Result<()> {
        // SAFETY: tutamak Child'a ait ve çağrı boyunca açıktır.
        unsafe { AssignProcessToJobObject(self.0, HANDLE(c.as_raw_handle())) }.map_err(io_error)
    }

    pub fn add_pid(&self, pid: u32) -> io::Result<()> {
        // SAFETY: tutamak bu işlevde açılıp kapatılır.
        unsafe {
            let p = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid).map_err(io_error)?;
            let r = AssignProcessToJobObject(self.0, p).map_err(io_error);
            let _ = CloseHandle(p);
            r
        }
    }

    /// Tutamağı kapatmak KILL_ON_JOB_CLOSE ile her süreci öldürür; eklenen süreçlerin çıkışı (en çok 5 sn) beklenir.
    pub fn kill(mut self) {
        let procs = std::mem::take(self.1.get_mut());
        drop(self);
        let end = Instant::now() + Duration::from_secs(5);
        for p in procs {
            let left = end.saturating_duration_since(Instant::now());
            // SAFETY: tutamak bu işlevde kapatılır.
            unsafe {
                WaitForSingleObject(p, left.as_millis() as u32);
                let _ = CloseHandle(p);
            }
        }
    }

    /// Kapanışta öldürmeyi kaldırır: kullanıcının belge açtığı Office kopyası canlı kalır.
    pub fn release(self) {
        let info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: info, boyutuyla birlikte çağrı boyunca geçerlidir.
        unsafe {
            let _ = SetInformationJobObject(self.0, JobObjectExtendedLimitInformation, &info as *const _ as *const _, size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        }
    }
}

impl Drop for KillJob {
    fn drop(&mut self) {
        // SAFETY: tutamak yalnız burada kapatılır.
        unsafe {
            let _ = CloseHandle(self.0);
            for p in self.1.get_mut().drain(..) {
                let _ = CloseHandle(p);
            }
        }
    }
}

/// Süreci bir kez açar; ad izin listesindeyse iş nesnesine ekler. Ekleme başarısızsa (izinli Office olduğu
/// için) aynı tutamakla öldürür. İzinsiz süreçe dokunulmaz. Dönüş: iş nesnesine eklendi mi.
pub fn adopt_checked(job: &KillJob, pid: u32, allowed: &[String]) -> bool {
    // SAFETY: tutamak bu işlevde açılıp kapatılır; arabellek boyutu uzunlukla birlikte verilir.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let name = String::from_utf16_lossy(&buf[..if named { len as usize } else { 0 }]);
        let name = name.rsplit(std::path::MAIN_SEPARATOR).next().unwrap_or("");
        let ok = named && allowed.iter().any(|a| a.eq_ignore_ascii_case(name));
        let added = ok && AssignProcessToJobObject(job.0, p).is_ok();
        if ok && !added {
            // Office iş nesnesi dışında kalmasın.
            let _ = TerminateProcess(p, 1);
        }
        if added {
            job.1.borrow_mut().push(p);
        } else {
            let _ = CloseHandle(p);
        }
        added
    }
}
