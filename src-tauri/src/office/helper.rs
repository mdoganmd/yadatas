//! Office yardımcısı (`Yadatas.exe --office-helper`): stdin'den istek alır, Word/Excel/PowerPoint'i COM
//! (late-bound IDispatch, adlı parametrelerle) ile sürüp PDF'e aktarır, yanıtları stdout'a yazar.
use super::detect::{detect, OfficeApps};
use super::protocol::{kind_of, OfficeKind, Reason, Reply, Request};
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Com::{
    CLSIDFromProgID, CoCreateInstance, CoInitializeEx, IDispatch, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
    DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO,
};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

/// Bir PowerPoint çağrısının dönmesi için bekleme sınırı.
const PPT_CALL_LIMIT: Duration = Duration::from_secs(60);
/// SaveAs (PDF yazma) büyük sunularda uzun sürer; koşucunun dosya başına 180 sn sınırının biraz altında kalır.
const PPT_SAVE_LIMIT: Duration = Duration::from_secs(170);

/// Sınır; testler `YD_OFFICE_PPT_LIMIT_MS` ile kısaltabilir (gerçek PowerPoint'i 60 sn dondurmadan denemek için).
fn ppt_limit(save: bool) -> Duration {
    std::env::var("YD_OFFICE_PPT_LIMIT_MS").ok().and_then(|s| s.parse().ok()).map(Duration::from_millis).unwrap_or(if save { PPT_SAVE_LIMIT } else { PPT_CALL_LIMIT })
}
/// Kapanış sırasında meşgul yeniden denemesi kısa tutulur (en çok 2 x 250 ms çağrı başına): yardımcının
/// `LeftOpen` yanıtı koşucunun bekleme süresi (20 sn) içinde gelsin.
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
const LOCALE_USER_DEFAULT: u32 = 0x0400;
const DISPID_PROPERTYPUT: i32 = -3;
const RPC_E_CALL_REJECTED: i32 = 0x8001_0001_u32 as i32;
const RPC_E_SERVERCALL_RETRYLATER: i32 = 0x8001_010A_u32 as i32;
const RPC_S_SERVER_UNAVAILABLE: i32 = 0x8007_06BA_u32 as i32;
/// Word: "parola yanlış" hata numarası.
const WORD_BAD_PASSWORD: i32 = 5408;
/// Parola sorusu çıkmasın diye verilen sahte parola.
const FAKE_PW: &str = "\u{1}";

// ---------------------------------------------------------------- yanıt çıkışı ve bekçi

type Out = Arc<Mutex<Box<dyn Write + Send>>>;

fn send(out: &Out, r: &Reply) {
    let line = serde_json::to_string(r).expect("reply serializes");
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = writeln!(o, "{line}");
    let _ = o.flush();
}

/// PowerPoint çağrısı donarsa ya da RPC koparsa yardımcıyı `Unresponsive` ile kapatır.
struct Watch {
    deadline: Mutex<Option<Instant>>,
    id: AtomicU32,
    out: Out,
    /// Şu an SaveAs çağrısı mı (uzun sınır).
    save: AtomicBool,
    /// Süren PowerPoint kopyası yardımcının kendisinin mi (değilse kullanıcınındır).
    own: AtomicBool,
}

impl Watch {
    fn die(&self) -> ! {
        let reason = if self.own.load(Relaxed) { Reason::OwnUnresponsive } else { Reason::Unresponsive };
        send(&self.out, &Reply::Failed { id: self.id.load(Relaxed), reason });
        std::process::exit(0);
    }

    fn arm(&self, on: bool) {
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = on.then(|| Instant::now() + ppt_limit(self.save.load(Relaxed)));
    }
}

fn spawn_watchdog(w: &Arc<Watch>) {
    let w = w.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(200));
        let late = w.deadline.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|d| Instant::now() > d);
        if late {
            w.die();
        }
    });
}

// ---------------------------------------------------------------- IDispatch sarmalayıcı

#[derive(Debug)]
struct ComErr {
    /// `DISP_E_EXCEPTION` ise uygulamanın kendi hata kodu (Word 5408 gibi).
    scode: i32,
}

impl ComErr {
    fn app_code(&self, n: i32) -> bool {
        self.scode & 0xFFFF == n
    }
}

/// Kapanışta (`shutting_down`) ölünmez: hata dönülür, kopya "açık" sayılır ve `LeftOpen` yine gönderilir.
/// Gerçekten donmuş PowerPoint'te yanıt gelmezse koşucunun 20 sn'lik süresi dolar ve iş nesnesi öldürülür.
fn should_die(busy: bool, hr: i32, shutting_down: bool) -> bool {
    !shutting_down && (busy || hr == RPC_S_SERVER_UNAVAILABLE)
}

#[derive(Clone)]
struct Disp {
    d: IDispatch,
    /// Yalnız PowerPoint için: çağrıları bekçiye bağlar.
    w: Option<Arc<Watch>>,
}

impl Disp {
    fn raw(&self, flags: DISPATCH_FLAGS, name: &str, mut args: Vec<VARIANT>, named: &[&str], put: bool) -> Result<VARIANT, ComErr> {
        let names: Vec<HSTRING> = std::iter::once(name).chain(named.iter().copied()).map(HSTRING::from).collect();
        let ptrs: Vec<PCWSTR> = names.iter().map(|h| PCWSTR(h.as_ptr())).collect();
        let mut ids = vec![0i32; ptrs.len()];
        if let Some(w) = &self.w {
            w.arm(true);
        }
        // SAFETY: ad dizileri ve kimlik arabelleği çağrı boyunca geçerlidir.
        let got = unsafe { self.d.GetIDsOfNames(&GUID::zeroed(), ptrs.as_ptr(), ptrs.len() as u32, LOCALE_USER_DEFAULT, ids.as_mut_ptr()) };
        if let Some(w) = &self.w {
            w.arm(false);
        }
        got.map_err(|_| ComErr { scode: 0 })?;
        let mut named_ids: Vec<i32> = if put { vec![DISPID_PROPERTYPUT] } else { ids[1..].to_vec() };
        // IDispatch kuralı: adlı bağımsız değişkenler dizinin başında, sıra rgdispidNamedArgs ile aynı;
        // adsızlar ondan sonra, ters sırada. Burada adlılar `args` başında verilir.
        let n_named = named_ids.len();
        args[n_named..].reverse();
        let params = DISPPARAMS { rgvarg: args.as_mut_ptr(), rgdispidNamedArgs: named_ids.as_mut_ptr(), cArgs: args.len() as u32, cNamedArgs: n_named as u32 };
        let mut tries = 0;
        loop {
            if let Some(w) = &self.w {
                w.arm(true);
            }
            let mut result = VARIANT::default();
            // SAFETY: EXCEPINFO sıfırlanmış başlangıç değeri geçerlidir; params'ın gösterdiği diziler yaşıyor.
            let mut exc: EXCEPINFO = unsafe { std::mem::zeroed() };
            let r = unsafe { self.d.Invoke(ids[0], &GUID::zeroed(), LOCALE_USER_DEFAULT, flags, &params, Some(&mut result), Some(&mut exc), None) };
            if let Some(w) = &self.w {
                w.arm(false);
            }
            match r {
                Ok(()) => return Ok(result),
                Err(e) => {
                    let hr = e.code().0;
                    let busy = hr == RPC_E_CALL_REJECTED || hr == RPC_E_SERVERCALL_RETRYLATER;
                    if busy && tries < if SHUTTING_DOWN.load(Relaxed) { 2 } else { 20 } {
                        tries += 1;
                        std::thread::sleep(Duration::from_millis(250));
                        continue;
                    }
                    if let Some(w) = &self.w {
                        if should_die(busy, hr, SHUTTING_DOWN.load(Relaxed)) {
                            w.die();
                        }
                    }
                    return Err(ComErr { scode: if exc.scode != 0 { exc.scode } else { exc.wCode as i32 } });
                }
            }
        }
    }

    fn get(&self, name: &str) -> Result<VARIANT, ComErr> {
        self.raw(DISPATCH_PROPERTYGET, name, vec![], &[], false)
    }

    fn put(&self, name: &str, v: impl Into<VARIANT>) -> Result<(), ComErr> {
        self.raw(DISPATCH_PROPERTYPUT, name, vec![v.into()], &[], true).map(|_| ())
    }

    fn obj(v: VARIANT, w: &Option<Arc<Watch>>) -> Result<Disp, ComErr> {
        let d = IDispatch::try_from(&v).map_err(|_| ComErr { scode: 0 })?;
        Ok(Disp { d, w: w.clone() })
    }

    fn child(&self, name: &str) -> Result<Disp, ComErr> {
        Self::obj(self.get(name)?, &self.w)
    }

    fn int(&self, name: &str) -> Result<i32, ComErr> {
        i32::try_from(&self.get(name)?).map_err(|_| ComErr { scode: 0 })
    }

    /// Koleksiyonun sıra numarasıyla öğesi (adsız tek bağımsız değişken).
    fn item(&self, i: i32) -> Result<Disp, ComErr> {
        Self::obj(self.raw(DISPATCH_FLAGS(DISPATCH_METHOD.0 | DISPATCH_PROPERTYGET.0), "Item", vec![i.into()], &[], false)?, &self.w)
    }

    /// Adlı parametrelerle yöntem çağrısı; verilmeyen parametreler hiç gönderilmez (DISP_E_PARAMNOTFOUND).
    fn call(&self, name: &str, args: Vec<(&str, VARIANT)>) -> Result<VARIANT, ComErr> {
        let (names, vals): (Vec<&str>, Vec<VARIANT>) = args.into_iter().unzip();
        self.raw(DISPATCH_METHOD, name, vals, &names, false)
    }

    fn call_obj(&self, name: &str, args: Vec<(&str, VARIANT)>) -> Result<Disp, ComErr> {
        Self::obj(self.call(name, args)?, &self.w)
    }
}

fn create(prog_id: &str, w: Option<Arc<Watch>>) -> Result<Disp, ComErr> {
    let err = |_: windows::core::Error| ComErr { scode: 0 };
    if let Some(w) = &w {
        w.arm(true);
    }
    // SAFETY: COM bu iş parçacığında başlatılmıştır.
    let made = unsafe {
        CLSIDFromProgID(&HSTRING::from(prog_id)).and_then(|clsid| CoCreateInstance::<_, IDispatch>(&clsid, None, CLSCTX_LOCAL_SERVER))
    };
    if let Some(w) = &w {
        w.arm(false);
    }
    Ok(Disp { d: made.map_err(err)?, w })
}

// ---------------------------------------------------------------- süreç yardımcıları

/// Çalışan süreçlerden görüntü adı `image` olanların numaraları (aynı oturumda erişilebilenler).
fn pids_of(image: &str) -> Vec<u32> {
    let mut pids = vec![0u32; 4096];
    let mut bytes = 0u32;
    // SAFETY: arabellek boyutu baytla verilir; açılan tutamaklar hemen kapatılır.
    unsafe {
        if EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut bytes).is_err() {
            return vec![];
        }
        pids.truncate(bytes as usize / 4);
        pids.into_iter()
            .filter(|&pid| {
                let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
                let _ = CloseHandle(p);
                let name = String::from_utf16_lossy(&buf[..if ok { len as usize } else { 0 }]);
                ok && name.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case(image))
            })
            .collect()
    }
}

/// Süreç DCOM başlatıcısı (`svchost.exe`) tarafından mı başlatıldı: kullanıcının kendi başlattığı Office'in
/// üst süreci `explorer.exe` gibi bir şeydir. Erken süreç bildirimi yalnız COM'la doğanlar için yapılır.
fn com_launched(pid: u32) -> bool {
    // SAFETY: anlık görüntü tutamağı bu işlevde açılıp kapatılır; dwSize doldurulur.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut all: Vec<(u32, u32, String)> = vec![];
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..std::mem::zeroed() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            all.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        let parent = all.iter().find(|x| x.0 == pid).map(|x| x.1);
        parent.is_some_and(|pp| all.iter().any(|x| x.0 == pp && x.2.eq_ignore_ascii_case("svchost.exe")))
    }
}

fn pid_of_window(hwnd: HWND) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: pid çağrı boyunca yaşar.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

// ---------------------------------------------------------------- yardımcı durumu

struct Helper {
    out: Out,
    watch: Arc<Watch>,
    apps: OfficeApps,
    word: Option<Disp>,
    excel: Option<Disp>,
    /// Yalnız yardımcının kendi başlattığı PowerPoint; kullanıcınınki burada tutulmaz.
    ppt: Option<Disp>,
}

fn v<T: Into<VARIANT>>(x: T) -> VARIANT {
    x.into()
}

fn pv(p: &Path) -> VARIANT {
    VARIANT::from(p.to_string_lossy().replace('/', "\\").as_str())
}

/// OOXML dosyası `PK` yerine OLE başlığı taşıyorsa şifrelidir; ikisi de değilse bozuktur.
fn sniff(src: &Path) -> Result<(), Reason> {
    let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "pptm") {
        return Ok(());
    }
    let mut head = [0u8; 4];
    std::fs::File::open(src).and_then(|mut f| f.read_exact(&mut head)).map_err(|_| Reason::OpenFailed)?;
    match head {
        [0x50, 0x4B, ..] => Ok(()),
        [0xD0, 0xCF, 0x11, 0xE0] => Err(Reason::Encrypted),
        _ => Err(Reason::OpenFailed),
    }
}

impl Helper {
    fn report(&self, pid: u32) {
        send(&self.out, &Reply::Pid { pid });
    }

    /// Yeni başlatılan kopyanın süreç numarasını bildirir; kullanıcının önceki kopyası olamaz.
    fn adopt(&self, pid: Option<u32>, before: &[u32], early: Option<u32>) -> Result<(), Reason> {
        match pid {
            Some(p) if !before.contains(&p) => {
                if early != Some(p) {
                    self.report(p);
                }
                Ok(())
            }
            _ => Err(Reason::OpenFailed),
        }
    }

    /// `f` (uygulamayı başlatan engelleyici çağrı) sürerken yeni doğan tek süreci hemen bildirir: başlatma
    /// sırasında gelen iptal ya da zaman aşımı, numara bildirilmeden yardımcıyı öldürüp Office'i sahipsiz bırakmasın.
    fn spotting<T>(&self, image: &'static str, before: &[u32], f: impl FnOnce() -> T) -> (T, Option<u32>) {
        let stop = Arc::new(AtomicBool::new(false));
        let found = Arc::new(AtomicU32::new(0));
        let (out, before_c, stop_c, found_c) = (self.out.clone(), before.to_vec(), stop.clone(), found.clone());
        let th = std::thread::spawn(move || {
            while !stop_c.load(Relaxed) {
                let new: Vec<u32> = pids_of(image).into_iter().filter(|p| !before_c.contains(p) && com_launched(*p)).collect();
                if let [pid] = new[..] {
                    found_c.store(pid, Relaxed);
                    send(&out, &Reply::Pid { pid });
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let r = f();
        stop.store(true, Relaxed);
        let _ = th.join();
        (r, Some(found.load(Relaxed)).filter(|&p| p != 0))
    }

    /// Uygulama başlığına benzersiz bir metin yazıp ana pencereyi ona göre bulur (Word, PowerPoint).
    fn window_pid(app: &Disp, class: &str) -> Option<u32> {
        let caption = format!("yadatas-{}-{:x}", std::process::id(), rand_tag());
        app.put("Caption", caption.as_str()).ok()?;
        (0..50).find_map(|_| {
            // SAFETY: dizeler çağrı boyunca yaşar.
            let hwnd = unsafe { FindWindowW(&HSTRING::from(class), &HSTRING::from(caption.as_str())) }.ok();
            hwnd.and_then(pid_of_window).or_else(|| {
                std::thread::sleep(Duration::from_millis(100));
                None
            })
        })
    }

    fn start_word(&mut self) -> Result<(), Reason> {
        let before = pids_of("WINWORD.EXE");
        let (app, early) = self.spotting("WINWORD.EXE", &before, || create("Word.Application", None));
        let app = app.map_err(|_| Reason::OpenFailed)?;
        let pid = Self::window_pid(&app, "OpusApp");
        if let Err(r) = self.adopt(pid, &before, early) {
            // Kopya bizimdi ama numarası bulunamadı; sahipsiz bırakmamak için kapatılır.
            if pid.is_none() {
                let _ = app.call("Quit", vec![("SaveChanges", v(0))]);
            }
            return Err(r);
        }
        let _ = app.put("Visible", false);
        let _ = app.put("DisplayAlerts", 0);
        // Makrolar asla çalışmasın: kilitlenemezse kopya kapatılır ve dosya açılmaz.
        if app.put("AutomationSecurity", 3).is_err() {
            let _ = app.call("Quit", vec![("SaveChanges", v(0))]);
            return Err(Reason::OpenFailed);
        }
        self.word = Some(app);
        Ok(())
    }

    fn start_excel(&mut self) -> Result<(), Reason> {
        let before = pids_of("EXCEL.EXE");
        let (app, early) = self.spotting("EXCEL.EXE", &before, || create("Excel.Application", None));
        let app = app.map_err(|_| Reason::OpenFailed)?;
        let pid = app.int("Hwnd").ok().and_then(|h| pid_of_window(HWND(h as isize as *mut _)));
        if let Err(r) = self.adopt(pid, &before, early) {
            if pid.is_none() {
                let _ = app.call("Quit", vec![]);
            }
            return Err(r);
        }
        let _ = app.put("Visible", false);
        let _ = app.put("DisplayAlerts", false);
        if app.put("AutomationSecurity", 3).is_err() {
            let _ = app.call("Quit", vec![]);
            return Err(Reason::OpenFailed);
        }
        self.excel = Some(app);
        Ok(())
    }

    fn word_convert(&mut self, req: &Request) -> Result<(), Reason> {
        if self.word.is_none() {
            self.start_word()?;
        }
        let app = self.word.clone().expect("started");
        let docs = app.child("Documents").map_err(|_| {
            self.word = None;
            Reason::OpenFailed
        })?;
        let doc = docs
            .call_obj(
                "Open",
                vec![
                    ("FileName", pv(&req.src)),
                    ("ConfirmConversions", v(false)),
                    ("ReadOnly", v(true)),
                    ("AddToRecentFiles", v(false)),
                    ("PasswordDocument", v(FAKE_PW)),
                    ("Visible", v(false)),
                    ("NoEncodingDialog", v(true)),
                ],
            )
            .map_err(|e| if e.app_code(WORD_BAD_PASSWORD) { Reason::Encrypted } else { Reason::OpenFailed })?;
        let r: Result<(), ComErr> = {
            // İşaretler PDF'e girmesin (asıl etkiyi Item=0 sağlar); pencere ya da özellik yoksa bu en iyi çabadır.
            if let Ok(f) = doc.child("ActiveWindow").and_then(|w| w.child("View")).and_then(|v| v.child("RevisionsFilter")) {
                let _ = f.put("Markup", 0);
                let _ = f.put("View", 0);
            }
            doc.call(
                "ExportAsFixedFormat",
                vec![
                    ("OutputFileName", pv(&req.dst)),
                    ("ExportFormat", v(17)),
                    ("OpenAfterExport", v(false)),
                    ("OptimizeFor", v(0)),
                    ("Item", v(0)),
                    ("IncludeDocProps", v(true)),
                    ("CreateBookmarks", v(1)),
                    ("DocStructureTags", v(true)),
                ],
            )
            .map(|_| ())
        };
        let _ = doc.call("Close", vec![("SaveChanges", v(0))]);
        r.map_err(|_| Reason::OpenFailed)
    }

    fn excel_convert(&mut self, req: &Request) -> Result<(), Reason> {
        if self.excel.is_none() {
            self.start_excel()?;
        }
        let app = self.excel.clone().expect("started");
        let books = app.child("Workbooks").map_err(|_| {
            self.excel = None;
            Reason::OpenFailed
        })?;
        let wb = books
            .call_obj(
                "Open",
                vec![
                    ("Filename", pv(&req.src)),
                    ("UpdateLinks", v(0)),
                    ("ReadOnly", v(true)),
                    ("Password", v(FAKE_PW)),
                    ("AddToMru", v(false)),
                ],
            )
            .map_err(|_| Reason::OpenFailed)?;
        let r = (|| -> Result<(), Reason> {
            if excel_is_empty(&app, &wb).map_err(|_| Reason::OpenFailed)? {
                return Err(Reason::Empty);
            }
            wb.call(
                "ExportAsFixedFormat",
                vec![
                    ("Type", v(0)),
                    ("Filename", pv(&req.dst)),
                    ("Quality", v(0)),
                    ("IncludeDocProperties", v(true)),
                    ("IgnorePrintAreas", v(false)),
                ],
            )
            .map(|_| ())
            .map_err(|_| Reason::OpenFailed)
        })();
        let _ = wb.call("Close", vec![("SaveChanges", v(false))]);
        r
    }

    fn ppt_convert(&mut self, req: &Request) -> Result<(), Reason> {
        let watch = Some(self.watch.clone());
        // Etkinleşmeden hemen önce bakılır: çalışıyorsa kullanıcınındır (kendi kopyamız hariç).
        let before = pids_of("POWERPNT.EXE");
        let user_owned = self.ppt.is_none() && !before.is_empty();
        self.watch.own.store(!user_owned, Relaxed);
        let app = match &self.ppt {
            Some(a) => a.clone(),
            None => {
                if user_owned {
                    create("PowerPoint.Application", watch).map_err(|_| Reason::OpenFailed)?
                } else {
                    let (a, early) = self.spotting("POWERPNT.EXE", &before, || create("PowerPoint.Application", watch));
                    let a = a.map_err(|_| Reason::OpenFailed)?;
                    let pid = Self::window_pid(&a, "PPTFrameClass");
                    // Pencere numarası COM'la doğmamışsa (kullanıcı tam o anda açtı) kopya kullanıcınındır:
                    // bildirilmez, `self.ppt` kurulmaz, kapatılmaz.
                    let ours = pid.is_some_and(|p| early == Some(p) || (!before.contains(&p) && com_launched(p)));
                    if pid.is_some() && !ours {
                        self.watch.own.store(false, Relaxed);
                        a
                    } else {
                        if let Err(r) = self.adopt(pid, &before, early) {
                            if pid.is_none() {
                                let _ = a.call("Quit", vec![]);
                            }
                            return Err(r);
                        }
                        self.ppt = Some(a.clone());
                        a
                    }
                }
            }
        };
        // Kullanıcının PowerPoint'inde değişen ayarlar iş sonunda, her biri ayrı denemeyle geri verilir.
        // Yardımcı sert öldürülürse (zaman aşımı, bekçi) geri verilemez; iptalde bu yola düşülmez (nazik kapanış).
        let saved_alerts = app.int("DisplayAlerts").ok();
        let saved_security = app.int("AutomationSecurity").ok();
        if saved_alerts.is_some() {
            let _ = app.put("DisplayAlerts", 1);
        }
        let r = if app.put("AutomationSecurity", 3).is_err() { Err(Reason::OpenFailed) } else { ppt_export(&app, req) };
        if let Some(a) = saved_alerts {
            let _ = app.put("DisplayAlerts", a);
        }
        if let Some(sec) = saved_security {
            let _ = app.put("AutomationSecurity", sec);
        }
        r
    }

    fn handle(&mut self, req: &Request) -> Reply {
        let id = req.id;
        match self.convert(req) {
            Ok(()) => Reply::Done { id },
            Err(reason) => Reply::Failed { id, reason },
        }
    }

    fn convert(&mut self, req: &Request) -> Result<(), Reason> {
        let kind = kind_of(&req.src).ok_or(Reason::OpenFailed)?;
        let (present, missing) = match kind {
            OfficeKind::Word => (self.apps.word, Reason::WordMissing),
            OfficeKind::Excel => (self.apps.excel, Reason::ExcelMissing),
            OfficeKind::PowerPoint => (self.apps.powerpoint, Reason::PowerpointMissing),
        };
        if !present {
            return Err(missing);
        }
        sniff(&req.src)?;
        match kind {
            OfficeKind::Word => self.word_convert(req),
            OfficeKind::Excel => self.excel_convert(req),
            OfficeKind::PowerPoint => self.ppt_convert(req),
        }
    }

    /// Kendi başlattığı uygulamaları kapatır; kullanıcı o sırada bu gizli kopyada belge açtıysa kopya
    /// görünür yapılır ve kapatılmaz.
    /// Dönüş: en az bir kopya kullanıcının belgesi yüzünden açık bırakıldı mı.
    fn shutdown(&mut self) -> bool {
        SHUTTING_DOWN.store(true, Relaxed);
        // `alerts`: Office'in varsayılan uyarı değeri; kopya kullanıcıya verilirken geri konur ki değişmiş belge
        // kapatılırken Office kaydetmeyi sorsun. `AutomationSecurity` 2 = msoAutomationSecurityByUI.
        let finish = |app: Option<Disp>, coll: &str, alerts: VARIANT, quit: Vec<(&str, VARIANT)>| {
            let Some(app) = app else { return false };
            // Sayım okunamazsa (kullanıcı hücre düzenliyor, iletişim kutusu açık) kopya açık sayılır: asla kapatılmaz.
            match app.child(coll).and_then(|c| c.int("Count")) {
                Ok(0) => {
                    let _ = app.call("Quit", quit);
                    false
                }
                _ => {
                    let _ = app.put("DisplayAlerts", alerts);
                    let _ = app.put("AutomationSecurity", 2);
                    let _ = app.put("Visible", true);
                    true
                }
            }
        };
        let w = finish(self.word.take(), "Documents", v(-1), vec![("SaveChanges", v(0))]);
        let x = finish(self.excel.take(), "Workbooks", v(true), vec![]);
        let p = finish(self.ppt.take(), "Presentations", v(2), vec![]);
        w || x || p
    }
}

fn vstr(v: &VARIANT) -> Option<String> {
    // SAFETY: vt BSTR ise bstrVal alanı geçerlidir.
    unsafe {
        let a = &v.Anonymous.Anonymous;
        (a.vt == VT_BSTR).then(|| a.Anonymous.bstrVal.to_string())
    }
}

fn norm(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

/// Aynı dosya bu PowerPoint'te zaten açık mı (sıralanamıyorsa güvenli tarafta: açık say).
fn open_already(coll: &Disp, src: &Path) -> bool {
    let want = norm(&src.to_string_lossy());
    let Ok(n) = coll.int("Count") else { return true };
    (1..=n).any(|i| match coll.item(i).and_then(|p| p.get("FullName")) {
        Ok(name) => vstr(&name).is_none_or(|s| norm(&s) == want),
        Err(_) => true,
    })
}

/// Geçici kopya; düşünce silinir (Office kapanışta dosyayı kısa süre tutabilir, yeniden denenir).
struct TempCopy(std::path::PathBuf);
impl Drop for TempCopy {
    fn drop(&mut self) {
        for _ in 0..20 {
            match std::fs::remove_file(&self.0) {
                Ok(()) => return,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

/// Sunuyu açıp PDF'e aktarır ve her çıkışta kendi açtığını kapatır. Dosya aynı PowerPoint'te zaten açıksa
/// (kullanıcının sunusu) o açılmaz, kapatılmaz: kopyası dönüştürülür.
fn ppt_export(app: &Disp, req: &Request) -> Result<(), Reason> {
    let coll = app.child("Presentations").map_err(|_| Reason::OpenFailed)?;
    let n0 = coll.int("Count").map_err(|_| Reason::OpenFailed)?;
    let open = |p: &Path| {
        coll.call_obj(
            "Open",
            vec![
                ("FileName", v(format!("{}::{FAKE_PW}", p.to_string_lossy().replace('/', "\\")).as_str())),
                ("ReadOnly", v(-1)),
                ("Untitled", v(0)),
                ("WithWindow", v(0)),
            ],
        )
        .map_err(|_| Reason::OpenFailed)
    };
    // Yeni bir nesne açıldıysa Count artar; artmadıysa dönen nesne kullanıcının sunusudur (yol metni
    // eşleşmese de: OneDrive URL'si, 8.3 ad, UNC) ve ona SaveAs/Close yapılmaz.
    let grown = || coll.int("Count").is_ok_and(|n| n > n0);
    let export = |pres: Disp| {
        // SaveAs gizli slaytları atlar (deneyle doğrulandı).
        if let Some(w) = &pres.w {
            w.save.store(true, Relaxed);
        }
        let r = pres.call("SaveAs", vec![("FileName", pv(&req.dst)), ("FileFormat", v(32))]);
        if let Some(w) = &pres.w {
            w.save.store(false, Relaxed);
        }
        let _ = pres.call("Close", vec![]);
        r.map(|_| ()).map_err(|_| Reason::OpenFailed)
    };
    if !open_already(&coll, &req.src) {
        let pres = open(&req.src)?;
        if grown() {
            return export(pres);
        }
    }
    // Aynı dosya zaten açık: kopyası dönüştürülür.
    let ext = req.src.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = std::env::temp_dir().join(format!("yd-{:x}.{ext}", rand_tag()));
    std::fs::copy(&req.src, &tmp).map_err(|_| Reason::OpenFailed)?;
    let _copy = TempCopy(tmp.clone());
    let pres = open(&tmp)?;
    if grown() {
        export(pres)
    } else {
        Err(Reason::OpenFailed)
    }
}

/// Görünür sayfa yoksa ya da hepsi boşsa doğru.
fn excel_is_empty(app: &Disp, wb: &Disp) -> Result<bool, ComErr> {
    let sheets = wb.child("Sheets")?;
    let wf = app.child("WorksheetFunction")?;
    for i in 1..=sheets.int("Count")? {
        let s = sheets.item(i)?;
        if s.int("Visible")? != -1 {
            continue;
        }
        // Grafik sayfasında UsedRange yoktur; içerik sayılır.
        let Ok(used) = s.child("UsedRange") else { return Ok(false) };
        let cells = i32::try_from(&wf.call("CountA", vec![("Arg1", VARIANT::from(used.d.clone()))])?).unwrap_or(1);
        let shapes = s.child("Shapes").and_then(|x| x.int("Count")).unwrap_or(0);
        if cells > 0 || shapes > 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

fn rand_tag() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

pub fn run<R: BufRead, W: Write + Send + 'static>(stdin: R, stdout: W) -> i32 {
    // SAFETY: COM bu iş parçacığında, tek iş parçacıklı daire olarak bir kez başlatılır.
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return 1;
    }
    let out: Out = Arc::new(Mutex::new(Box::new(stdout)));
    let watch = Arc::new(Watch { deadline: Mutex::new(None), id: AtomicU32::new(0), out: out.clone(), save: AtomicBool::new(false), own: AtomicBool::new(false) });
    spawn_watchdog(&watch);
    let mut h = Helper { out: out.clone(), watch: watch.clone(), apps: detect(), word: None, excel: None, ppt: None };
    for line in stdin.lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<Request>(&line) else { continue };
        watch.id.store(req.id, Relaxed);
        let reply = h.handle(&req);
        send(&out, &reply);
    }
    if h.shutdown() {
        send(&out, &Reply::LeftOpen);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    #[test]
    fn shutdown_never_dies_on_rpc_errors() {
        assert!(should_die(true, RPC_E_CALL_REJECTED, false));
        assert!(should_die(false, RPC_S_SERVER_UNAVAILABLE, false));
        assert!(!should_die(false, 0, false));
        assert!(!should_die(true, RPC_E_CALL_REJECTED, true));
        assert!(!should_die(false, RPC_S_SERVER_UNAVAILABLE, true));
    }

    #[test]
    fn user_launched_process_is_not_com_launched() {
        // Testin kendi başlattığı süreçin üstü svchost değildir; olmayan süreç de değildir.
        let mut c = std::process::Command::new("ping.exe").args(["-n", "30", "127.0.0.1"]).creation_flags(0x0800_0000).spawn().unwrap();
        let r = com_launched(c.id());
        let _ = c.kill();
        let _ = c.wait();
        assert!(!r);
        assert!(!com_launched(0xFFFF_FFF0));
    }
}
