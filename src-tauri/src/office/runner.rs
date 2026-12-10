//! Office yardımcısını sürer: dosyaları sırayla gönderir, zaman aşımı, iptal ve süreç temizliğini yönetir.
use super::job::{adopt_checked, KillJob};
use super::protocol::{kind_of, ErrorCode, OfficeKind, Reason, Reply, Request, TIMEOUT_CODE};
use crate::dto::ErrorDto;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const FILE_TIMEOUT: Duration = Duration::from_secs(180);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Yardımcının stdin kapanınca temiz çıkması için tanınan süre.
const GRACE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(100);

pub struct HelperCmd {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub allowed_images: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum OfficeOutcome {
    Written { path: PathBuf },
    Failed { code: ErrorCode },
}

#[derive(Debug, PartialEq)]
pub enum OfficeProgress {
    Started { file: usize },
    Finished { file: usize, outcome: OfficeOutcome },
}

pub struct OfficeResult {
    pub outcomes: Vec<OfficeOutcome>,
    pub cancelled: bool,
}

enum Ev {
    Reply(Reply),
    Eof,
}

struct Helper {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Ev>,
    job: KillJob,
    allowed: Vec<String>,
}

impl Helper {
    fn start(cmd: &HelperCmd) -> Option<Helper> {
        let job = KillJob::new().ok()?;
        let mut child = Command::new(&cmd.exe)
            .args(&cmd.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .ok()?;
        if job.add_child(&child).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let stdin = child.stdin.take()?;
        let out = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Ok(reply) = serde_json::from_str::<Reply>(&line) {
                    if tx.send(Ev::Reply(reply)).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(Ev::Eof);
        });
        Some(Helper { child, stdin, rx, job, allowed: cmd.allowed_images.clone() })
    }

    /// Yardımcıyı toplar. `graceful`: stdin kapatılır ve yardımcının temiz çıkması (en çok 20 sn) beklenir; böylece
    /// kendi Office kopyalarını kapatır, kullanıcının PowerPoint ayarlarını geri verir. Kullanıcı kopyada belge
    /// açtıysa (`LeftOpen`) iş nesnesi serbest bırakılır ve kopya yaşar. Zaman aşımı ve çökmede doğrudan öldürülür.
    fn close(mut self, graceful: bool) {
        drop(self.stdin);
        let mut left_open = false;
        if graceful {
            let end = Instant::now() + GRACE;
            let mut exited = false;
            while Instant::now() < end {
                match self.rx.recv_timeout(POLL) {
                    Ok(Ev::Reply(Reply::LeftOpen)) => left_open = true,
                    Ok(Ev::Reply(Reply::Pid { pid })) => {
                        adopt_checked(&self.job, pid, &self.allowed);
                    }
                    Ok(Ev::Reply(_)) | Err(RecvTimeoutError::Timeout) => {}
                    Ok(Ev::Eof) | Err(RecvTimeoutError::Disconnected) => {
                        exited = true;
                        break;
                    }
                }
            }
            if exited && left_open {
                let _ = self.child.wait();
                self.job.release();
                return;
            }
        }
        self.job.kill();
        let _ = self.child.wait();
    }
}

enum Step {
    Outcome(OfficeOutcome),
    Cancelled,
}

fn failed(code: ErrorCode) -> OfficeOutcome {
    OfficeOutcome::Failed { code }
}

pub fn convert_office(
    inputs: &[PathBuf],
    out_dir: Option<&Path>,
    helper_cmd: &HelperCmd,
    timeout: Duration,
    cancel: &Arc<AtomicBool>,
    mut emit: impl FnMut(OfficeProgress),
) -> OfficeResult {
    let mut outcomes = Vec::new();
    let mut helper: Option<Helper> = None;
    let mut ppt_dead = false;
    let mut cancelled = false;
    for (file, src) in inputs.iter().enumerate() {
        if cancel.load(Relaxed) {
            cancelled = true;
            break;
        }
        emit(OfficeProgress::Started { file });
        let step = if ppt_dead && kind_of(src) == Some(OfficeKind::PowerPoint) {
            Step::Outcome(failed(Reason::Unresponsive.code()))
        } else {
            convert_one(file as u32 + 1, src, out_dir, helper_cmd, timeout, cancel, &mut helper, &mut ppt_dead)
        };
        match step {
            Step::Outcome(outcome) => {
                emit(OfficeProgress::Finished { file, outcome: clone_outcome(&outcome) });
                outcomes.push(outcome);
            }
            Step::Cancelled => {
                cancelled = true;
                break;
            }
        }
    }
    if let Some(h) = helper {
        h.close(true);
    }
    OfficeResult { outcomes, cancelled }
}

fn clone_outcome(o: &OfficeOutcome) -> OfficeOutcome {
    match o {
        OfficeOutcome::Written { path } => OfficeOutcome::Written { path: path.clone() },
        OfficeOutcome::Failed { code } => OfficeOutcome::Failed { code },
    }
}

#[allow(clippy::too_many_arguments)]
fn convert_one(
    id: u32,
    src: &Path,
    out_dir: Option<&Path>,
    cmd: &HelperCmd,
    timeout: Duration,
    cancel: &AtomicBool,
    slot: &mut Option<Helper>,
    ppt_dead: &mut bool,
) -> Step {
    let dir = out_dir
        .or_else(|| src.parent().filter(|p| !p.as_os_str().is_empty()))
        .unwrap_or(Path::new("."));
    // Yalnız bulutta duran (OneDrive yer tutucusu) dosya açılmaz: Office onu ağdan indirirdi.
    if is_cloud_only(src) {
        return Step::Outcome(failed(Reason::OpenFailed.code()));
    }
    let tmp = match pdf_core::convert::office_temp_path(dir) {
        Ok(p) => p,
        Err(e) => return Step::Outcome(failed(ErrorDto::from(e).code)),
    };
    let step = talk(id, src, &tmp, cmd, timeout, cancel, slot, ppt_dead);
    let step = match step {
        // Office hata vermeden yazmadıysa geçici dosya boş kalır; boş "PDF" yayımlanmaz.
        Step::Outcome(OfficeOutcome::Written { .. }) if std::fs::metadata(&tmp).map_or(true, |m| m.len() == 0) => {
            Step::Outcome(failed(Reason::OpenFailed.code()))
        }
        Step::Outcome(OfficeOutcome::Written { .. }) => {
            let stem = pdf_core::convert::conversion_stem(src);
            match pdf_core::convert::publish_new(&tmp, dir, &stem, ".pdf", cancel) {
                Ok(path) => Step::Outcome(OfficeOutcome::Written { path }),
                Err(pdf_core::CoreError::Cancelled) => Step::Cancelled,
                Err(e) => Step::Outcome(failed(ErrorDto::from(e).code)),
            }
        }
        other => other,
    };
    // Başarıda dosya taşındığı için yok; her başarısızlıkta kalıntı silinir. Öldürülen Office dosyayı
    // biraz daha tutabilir (paylaşım ihlali), bu yüzden kısaca yeniden denenir.
    for _ in 0..20 {
        match std::fs::remove_file(&tmp) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    step
}

fn is_cloud_only(src: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(src).is_ok_and(|m| pdf_core::md_pdf::is_offline(m.file_attributes()))
}

/// Yardımcıya tek istek gönderir; `Written` yalnız yardımcının `Done` demesi demektir (yol henüz geçici).
#[allow(clippy::too_many_arguments)]
fn talk(
    id: u32,
    src: &Path,
    tmp: &Path,
    cmd: &HelperCmd,
    timeout: Duration,
    cancel: &AtomicBool,
    slot: &mut Option<Helper>,
    ppt_dead: &mut bool,
) -> Step {
    let open_failed = || Step::Outcome(failed(Reason::OpenFailed.code()));
    if slot.is_none() {
        *slot = Helper::start(cmd);
    }
    let Some(h) = slot.as_mut() else { return open_failed() };
    let req = Request { id, src: src.to_path_buf(), dst: tmp.to_path_buf() };
    let line = serde_json::to_string(&req).expect("request serializes");
    if writeln!(h.stdin, "{line}").and_then(|()| h.stdin.flush()).is_err() {
        slot.take().expect("helper present").close(false);
        return open_failed();
    }
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Relaxed) {
            slot.take().expect("helper present").close(true);
            return Step::Cancelled;
        }
        let now = Instant::now();
        if now >= deadline {
            slot.take().expect("helper present").close(false);
            return Step::Outcome(failed(TIMEOUT_CODE));
        }
        let h = slot.as_mut().expect("helper present");
        match h.rx.recv_timeout(POLL.min(deadline - now)) {
            Ok(Ev::Reply(Reply::Pid { pid })) => {
                if !adopt_checked(&h.job, pid, &cmd.allowed_images) {
                    slot.take().expect("helper present").close(false);
                    return open_failed();
                }
            }
            Ok(Ev::Reply(Reply::Done { id: got })) if got == id => {
                return Step::Outcome(OfficeOutcome::Written { path: tmp.to_path_buf() });
            }
            Ok(Ev::Reply(Reply::Failed { id: got, reason })) if got == id => {
                if matches!(reason, Reason::Unresponsive | Reason::OwnUnresponsive) {
                    // Kullanıcının PowerPoint'i takıldıysa kalan sunular düşer; kendi kopyamızsa yalnız yardımcı yenilenir.
                    *ppt_dead |= reason == Reason::Unresponsive;
                    slot.take().expect("helper present").close(false);
                }
                return Step::Outcome(failed(reason.code()));
            }
            Ok(Ev::Reply(_)) => {}
            Ok(Ev::Eof) | Err(RecvTimeoutError::Disconnected) => {
                slot.take().expect("helper present").close(false);
                return open_failed();
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testtmp;
    use std::collections::BTreeSet;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    fn fake() -> PathBuf {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/examples/fake_office_helper.exe");
        assert!(p.exists(), "önce derle: cargo build -j 2 -p app --example fake_office_helper ({})", p.display());
        p
    }

    fn cmd(allowed: &[&str], pidfile: Option<&Path>) -> HelperCmd {
        HelperCmd {
            exe: fake(),
            args: pidfile.map(|p| vec![p.to_string_lossy().into_owned()]).unwrap_or_default(),
            allowed_images: allowed.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = testtmp::dir(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn files(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|n| { let p = dir.join(n); std::fs::write(&p, b"x").unwrap(); p }).collect()
    }

    fn run(inputs: &[PathBuf], out: Option<&Path>, c: &HelperCmd, timeout: Duration) -> OfficeResult {
        convert_office(inputs, out, c, timeout, &Arc::new(AtomicBool::new(false)), |_| {})
    }

    fn names(dir: &Path) -> BTreeSet<String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }

    fn alive(pid: u32) -> bool {
        // SAFETY: tutamak bu işlevde açılıp kapatılır.
        unsafe {
            let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
            let mut code = 0u32;
            let ok = GetExitCodeProcess(p, &mut code).is_ok();
            let _ = CloseHandle(p);
            ok && code == 259
        }
    }

    fn gone_soon(pid: u32) -> bool {
        (0..40).any(|_| { std::thread::sleep(Duration::from_millis(50)); !alive(pid) })
    }

    fn ping() -> std::process::Child {
        Command::new("ping.exe").args(["-n", "600", "127.0.0.1"]).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).spawn().unwrap()
    }

    fn kill_ping(mut c: std::process::Child) {
        let _ = c.kill();
        let _ = c.wait();
    }

    fn code(o: &OfficeOutcome) -> &str {
        match o {
            OfficeOutcome::Failed { code } => code,
            OfficeOutcome::Written { .. } => "written",
        }
    }

    fn codes(r: &OfficeResult) -> Vec<&str> {
        r.outcomes.iter().map(code).collect()
    }

    #[test]
    fn kind_of_maps_every_extension() {
        for e in ["docx", "doc", "rtf", "odt", "docm"] {
            assert_eq!(kind_of(Path::new(&format!("a.{e}"))), Some(OfficeKind::Word), "{e}");
        }
        for e in ["xlsx", "xls", "xlsm"] {
            assert_eq!(kind_of(Path::new(&format!("a.{e}"))), Some(OfficeKind::Excel), "{e}");
        }
        for e in ["pptx", "ppt", "pptm"] {
            assert_eq!(kind_of(Path::new(&format!("a.{e}"))), Some(OfficeKind::PowerPoint), "{e}");
        }
        assert_eq!(kind_of(Path::new("RAPOR.DOCX")), Some(OfficeKind::Word));
        assert_eq!(kind_of(Path::new("a.pdf")), None);
        assert_eq!(kind_of(Path::new("a.txt")), None);
    }

    #[test]
    fn ok_files_written_next_to_source() {
        let d = dir("ok");
        let inputs = files(&d, &["ok1.docx", "ok2.docx"]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        assert_eq!(r.outcomes, vec![OfficeOutcome::Written { path: d.join("ok1.pdf") }, OfficeOutcome::Written { path: d.join("ok2.pdf") }]);
        let want: BTreeSet<String> = ["ok1.docx", "ok2.docx", "ok1.pdf", "ok2.pdf"].map(String::from).into();
        assert_eq!(names(&d), want);
    }

    #[test]
    fn unwritable_out_dir() {
        let d = dir("unw");
        let inputs = files(&d, &["ok1.docx", "ok2.docx"]);
        let missing = d.join("yok");
        // Yardımcı hiç başlatılmamalı: var olmayan exe başlatılsaydı kod office_open_failed olurdu.
        let c = HelperCmd { exe: d.join("yok.exe"), args: vec![], allowed_images: vec![] };
        let r = run(&inputs, Some(&missing), &c, Duration::from_secs(5));
        assert_eq!(codes(&r), vec!["not_found", "not_found"]);
    }

    #[test]
    fn missing_type() {
        let d = dir("miss");
        let inputs = files(&d, &["missing.docx", "ok1.docx"]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["office_word_missing", "written"]);
    }

    #[test]
    fn name_clash_gets_suffix() {
        let d = dir("clash");
        let inputs = files(&d, &["ok1.docx"]);
        std::fs::write(d.join("ok1.pdf"), b"eski").unwrap();
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        assert_eq!(r.outcomes, vec![OfficeOutcome::Written { path: d.join("ok1 (2).pdf") }]);
        assert_eq!(std::fs::read(d.join("ok1.pdf")).unwrap(), b"eski");
    }

    #[test]
    fn encrypted_fails_only_itself() {
        let d = dir("enc");
        let inputs = files(&d, &["ok1.docx", "enc.docx", "ok2.docx"]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["written", "office_encrypted", "written"]);
    }

    #[test]
    fn hang_times_out_and_next_continues() {
        let d = dir("hang");
        let inputs = files(&d, &["hang.docx", "ok1.docx"]);
        let t = Instant::now();
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(2));
        assert_eq!(codes(&r), vec!["office_timeout", "written"]);
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(!names(&d).iter().any(|n| n.starts_with(".yd-")));
    }

    #[test]
    fn crash_restarts_helper() {
        let d = dir("crash");
        let inputs = files(&d, &["crash.docx", "ok1.docx"]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["office_open_failed", "written"]);
    }

    #[test]
    fn timeout_kills_reported_pid() {
        let d = dir("pidkill");
        let p = ping();
        let inputs = files(&d, &["pid.docx"]);
        std::fs::write(&inputs[0], p.id().to_string()).unwrap();
        let r = run(&inputs, None, &cmd(&["ping.exe"], None), Duration::from_secs(2));
        // İş nesnesi kapanırken eklenen sürecin çıkışı beklenir: dönüşte ölmüş olmalı.
        let gone = !alive(p.id());
        kill_ping(p);
        assert_eq!(codes(&r), vec!["office_timeout"]);
        assert!(gone, "bildirilen süreç iş nesnesiyle ölmeliydi");
    }

    #[test]
    fn left_open_copy_survives_graceful_end() {
        let d = dir("leftopen");
        let p = ping();
        let inputs = files(&d, &["leftopen.docx"]);
        std::fs::write(&inputs[0], p.id().to_string()).unwrap();
        let r = run(&inputs, None, &cmd(&["ping.exe"], None), Duration::from_secs(20));
        let still = alive(p.id());
        kill_ping(p);
        assert_eq!(codes(&r), vec!["written"]);
        assert!(still, "kullanıcının belge açtığı kopya öldürüldü");
    }

    #[test]
    fn user_process_survives() {
        let d = dir("usersurv");
        let p = ping();
        let inputs = files(&d, &["hang.docx"]);
        let r = run(&inputs, None, &cmd(&["ping.exe"], None), Duration::from_secs(2));
        let still = alive(p.id());
        kill_ping(p);
        assert_eq!(codes(&r), vec!["office_timeout"]);
        assert!(still);
    }

    #[test]
    fn wrong_image_not_adopted() {
        let d = dir("wrongimg");
        let p = ping();
        let inputs = files(&d, &["pid.docx"]);
        std::fs::write(&inputs[0], p.id().to_string()).unwrap();
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        // Eklenmediği gibi yabancı bir süreç öldürülmez de.
        std::thread::sleep(Duration::from_millis(300));
        let still = alive(p.id());
        kill_ping(p);
        assert_eq!(codes(&r), vec!["office_open_failed"]);
        assert!(still);
    }

    #[test]
    fn cancel_stops_and_cleans() {
        let d = dir("cancel");
        let pf = d.join("pids.txt");
        let inputs = files(&d, &["hang.docx", "ok1.docx"]);
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(300)); c2.store(true, Relaxed); });
        let t = Instant::now();
        let r = convert_office(&inputs, None, &cmd(&[], Some(&pf)), Duration::from_secs(60), &cancel, |_| {});
        assert!(r.cancelled);
        assert!(r.outcomes.len() <= 1);
        assert!(t.elapsed() < Duration::from_secs(30)); // yanıtsız yardımcı: 20 sn nazik kapanış süresi + öldürme
        assert!(!names(&d).iter().any(|n| n.starts_with(".yd-")));
        let pid: u32 = std::fs::read_to_string(&pf).unwrap().lines().last().unwrap().parse().unwrap();
        assert!(gone_soon(pid), "yardımcı süreç kapanmalıydı");
    }

    #[test]
    fn unresponsive_skips_remaining_powerpoint() {
        let d = dir("ppt");
        let pf = d.join("pids.txt");
        let inputs = files(&d, &["pptstuck.pptx", "ok.pptx", "ok.docx"]);
        let r = run(&inputs, None, &cmd(&[], Some(&pf)), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["office_unresponsive", "office_unresponsive", "written"]);
        let pids: BTreeSet<String> = std::fs::read_to_string(&pf).unwrap().lines().map(String::from).collect();
        assert_eq!(pids.len(), 2, "yeni yardımcı başlamalıydı");
    }

    #[test]
    fn own_powerpoint_hang_restarts_helper_and_continues() {
        let d = dir("pptown");
        let pf = d.join("pids.txt");
        let inputs = files(&d, &["pptown.pptx", "ok.pptx"]);
        let r = run(&inputs, None, &cmd(&[], Some(&pf)), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["office_unresponsive", "written"]);
        let pids: BTreeSet<String> = std::fs::read_to_string(&pf).unwrap().lines().map(String::from).collect();
        assert_eq!(pids.len(), 2, "yeni yardımcı başlamalıydı");
    }

    #[test]
    fn empty_temp_after_done_fails() {
        let d = dir("zero");
        let inputs = files(&d, &["zero.docx"]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["office_open_failed"]);
        assert!(!names(&d).iter().any(|n| n.starts_with(".yd-") || n.ends_with(".pdf")), "{:?}", names(&d));
    }

    #[test]
    fn cloud_only_file_fails_without_opening() {
        let d = dir("cloud");
        let pf = d.join("pids.txt");
        let inputs = files(&d, &["ok1.docx"]);
        // FILE_ATTRIBUTE_OFFLINE (0x1000): OneDrive yer tutucusuyla aynı denetim maskesi.
        let st = Command::new("powershell").args(["-NoProfile", "-Command", &format!("(Get-Item -LiteralPath '{}').Attributes = 'Archive,Offline'", inputs[0].display())]).creation_flags(CREATE_NO_WINDOW).status().unwrap();
        assert!(st.success());
        assert!(is_cloud_only(&inputs[0]));
        let r = run(&inputs, None, &cmd(&[], Some(&pf)), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["office_open_failed"]);
        assert!(!pf.exists(), "yardımcı hiç başlamamalıydı");
    }

    #[test]
    fn hold_file_open_leaves_no_temp() {
        let d = dir("hold");
        let inputs = files(&d, &["hold.docx"]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(2));
        assert_eq!(codes(&r), vec!["office_timeout"]);
        assert!(!names(&d).iter().any(|n| n.starts_with(".yd-")), "{:?}", names(&d));
    }

    #[test]
    fn stale_duplicate_reply_is_ignored() {
        let d = dir("dup");
        let inputs = files(&d, &["dup.docx", "okslow.docx"]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        assert_eq!(codes(&r), vec!["written", "written"]);
        let OfficeOutcome::Written { path } = &r.outcomes[1] else { unreachable!() };
        assert!(std::fs::read(path).unwrap().starts_with(b"%PDF-fake"), "ikinci dosya eski yanıtla tamamlandı");
    }

    #[test]
    fn turkish_long_name() {
        let d = dir("tr");
        let name = format!("ok-çğıöşü İŞ {}.docx", "a".repeat(180));
        let inputs = files(&d, &[&name]);
        let r = run(&inputs, None, &cmd(&[], None), Duration::from_secs(20));
        let OfficeOutcome::Written { path } = &r.outcomes[0] else { panic!("{:?}", r.outcomes) };
        let out = path.file_name().unwrap().to_string_lossy();
        assert!(out.encode_utf16().count() <= 200, "{out}");
        assert!(out.starts_with("ok-çğıöşü İŞ ") && out.ends_with(".pdf"));
    }
}
