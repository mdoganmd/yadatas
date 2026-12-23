// Gerçek Office ile uçtan uca denemeler (bu bilgisayarda Office 2021 kurulu). Office yoksa ilgili test atlanır.
// Çalıştırma: cargo test -j 2 -p app --test office_real -- --test-threads=1
// Testler yalnız kendi başlattıkları süreçleri ele alır: süreç kümeleri koşu öncesiyle karşılaştırılır.
use app_lib::office::detect::detect;
use app_lib::office::protocol::OfficeKind;
use app_lib::office::runner::{convert_office, HelperCmd, OfficeOutcome, OfficeProgress, OfficeResult};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Testler Office'in tek örnekli davranışına ve süreç kümelerine dayandığı için sırayla çalışır
/// (`cargo test --workspace` varsayılan olarak paralel koşar).
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

const LONG: Duration = Duration::from_secs(150);

/// Bir önceki testin PowerPoint'i hâlâ kapanıyor olabilir: kısa süre beklenir, sonra kullanıcınınki sayılır.
fn ppt_running() -> bool {
    for _ in 0..40 {
        if !office_procs().iter().any(|(n, _)| n == "POWERPNT.EXE") {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    true
}

fn have(kind: OfficeKind) -> bool {
    let d = detect();
    let ok = match kind {
        OfficeKind::Word => d.word,
        OfficeKind::Excel => d.excel,
        OfficeKind::PowerPoint => d.powerpoint,
    };
    if !ok {
        eprintln!("atlandı: {kind:?} kurulu değil");
    }
    ok
}

fn cmd() -> HelperCmd {
    HelperCmd {
        exe: env!("CARGO_BIN_EXE_app").into(),
        args: vec!["--office-helper".into()],
        allowed_images: ["WINWORD.EXE", "EXCEL.EXE", "POWERPNT.EXE"].map(String::from).into(),
    }
}

/// Test başına geçici klasör; bitince silinir.
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("yd-real-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/office").join(name);
    assert!(p.exists(), "örnek dosya yok: {} (pwsh scripts/make_office_fixtures.ps1)", p.display());
    p
}

/// Örnek dosyaları geçici klasöre kopyalar (çıktılar depoya yazılmasın).
fn stage(t: &Tmp, names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(|n| { let p = t.0.join(n); std::fs::copy(fixture(n), &p).unwrap(); p }).collect()
}

fn run(inputs: &[PathBuf], timeout: Duration) -> OfficeResult {
    convert_office(inputs, None, &cmd(), timeout, &Arc::new(AtomicBool::new(false)), |_| {})
}

fn code(o: &OfficeOutcome) -> String {
    match o {
        OfficeOutcome::Failed { code } => code.to_string(),
        OfficeOutcome::Written { .. } => "written".into(),
    }
}

fn codes(r: &OfficeResult) -> Vec<String> {
    r.outcomes.iter().map(code).collect()
}

fn written(o: &OfficeOutcome) -> &Path {
    match o {
        OfficeOutcome::Written { path } => path,
        other => panic!("yazılmadı: {other:?}"),
    }
}

/// (görüntü adı, numara) kümesi: yalnız Office süreçleri.
fn office_procs() -> BTreeSet<(String, u32)> {
    let out = Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split("\",\"").map(|s| s.trim_matches('"'));
            let (name, pid) = (f.next()?.to_uppercase(), f.next()?.parse().ok()?);
            matches!(name.as_str(), "WINWORD.EXE" | "EXCEL.EXE" | "POWERPNT.EXE").then_some((name, pid))
        })
        .collect()
}

/// Koşu öncesinden fazla süreç kalmadığını, kısa süre bekleyerek doğrular (süreç çıkışı eşzamansızdır).
fn assert_no_new_office(before: &BTreeSet<(String, u32)>) {
    let mut extra = BTreeSet::new();
    for _ in 0..50 {
        extra = office_procs().difference(before).cloned().collect();
        if extra.is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("kalan Office süreçleri: {extra:?}");
}

fn contains(doc: &pdf_core::Document, needle: &str) -> bool {
    (0..doc.page_count()).any(|i| !doc.search_page(i, needle, 1).unwrap().is_empty())
}

fn open_pdf(p: &Path) -> pdf_core::Document {
    pdf_core::Document::open(p, None).unwrap()
}

#[test]
fn word_docx_to_pdf() {
    let _g = serial();
    if !have(OfficeKind::Word) {
        return;
    }
    let t = Tmp::new("word");
    let r = run(&stage(&t, &["metin.docx"]), LONG);
    let doc = open_pdf(written(&r.outcomes[0]));
    assert_eq!(doc.page_count(), 2);
    assert!(!contains(&doc, "YORUM-METNI"), "yorum PDF'e girdi");
    assert!(!contains(&doc, "SILINEN-METIN"), "izlenen silme PDF'e girdi");
    assert!(contains(&doc, "EKLENEN-METIN"), "izlenen ekleme yok");
    assert!(doc.outline_count() >= 2, "yer imi: {}", doc.outline_count());
}

#[test]
fn doc_rtf_odt_docm_to_pdf() {
    let _g = serial();
    if !have(OfficeKind::Word) {
        return;
    }
    let t = Tmp::new("wordfmt");
    let r = run(&stage(&t, &["eski.doc", "metin.rtf", "metin.odt", "makrolu.docm"]), LONG);
    assert_eq!(codes(&r), vec!["written"; 4]);
}

#[test]
fn excel_visible_sheets_only() {
    let _g = serial();
    if !have(OfficeKind::Excel) {
        return;
    }
    let t = Tmp::new("excel");
    let r = run(&stage(&t, &["tablo.xlsx"]), LONG);
    let doc = open_pdf(written(&r.outcomes[0]));
    assert!(!contains(&doc, "GIZLI-SAYFA"), "gizli sayfa PDF'e girdi");
    assert!(contains(&doc, "SAYFA-BIR") && contains(&doc, "SAYFA-IKI"));
}

#[test]
fn excel_empty() {
    let _g = serial();
    if !have(OfficeKind::Excel) {
        return;
    }
    let t = Tmp::new("excelempty");
    let r = run(&stage(&t, &["bos.xlsx"]), LONG);
    assert_eq!(codes(&r), vec!["office_empty"]);
}

#[test]
fn powerpoint_hidden_slide_skipped() {
    let _g = serial();
    if !have(OfficeKind::PowerPoint) {
        return;
    }
    let t = Tmp::new("ppt");
    let r = run(&stage(&t, &["sunum.pptx"]), LONG);
    let doc = open_pdf(written(&r.outcomes[0]));
    assert_eq!(doc.page_count(), 2);
    assert!(!contains(&doc, "NOT-METNI"), "not metni PDF'e girdi");
}

#[test]
fn encrypted_each_kind() {
    let _g = serial();
    let before = office_procs();
    let t = Tmp::new("enc");
    let r = run(&stage(&t, &["sifreli.docx", "sifreli.xlsx", "sifreli.pptx"]), LONG);
    assert_eq!(codes(&r), vec!["office_encrypted"; 3]);
    // Koklama dosya başlığından yapılır: Office hiç başlatılmamış olmalı.
    assert_eq!(office_procs().difference(&before).count(), 0);
}

#[test]
fn broken_file() {
    let _g = serial();
    if !have(OfficeKind::Word) {
        return;
    }
    let t = Tmp::new("broken");
    let start = Instant::now();
    let r = run(&stage(&t, &["bozuk.docx"]), LONG);
    assert_eq!(codes(&r), vec!["office_open_failed"]);
    assert!(start.elapsed() < Duration::from_secs(60));
}

/// Adı Türkçe karakterli, boşluklu ve yolu ~210 karakterli bir klasöre kopyalar.
fn long_dir(t: &Tmp) -> PathBuf {
    let mut name = String::from("Çalışma Raporu ğüşıöç ");
    let base = t.0.display().to_string().chars().count() + 1;
    while base + name.chars().count() < 210 {
        name.push('k');
    }
    let d = t.0.join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn turkish_long_spaced_name() {
    let _g = serial();
    let t = Tmp::new("long");
    let d = long_dir(&t);
    let mut inputs = vec![];
    if have(OfficeKind::Word) {
        let p = d.join("Çalışma Raporu ğüşıöç.docx");
        std::fs::copy(fixture("metin.docx"), &p).unwrap();
        inputs.push(p);
    }
    if have(OfficeKind::Excel) {
        let p = d.join("Çalışma Raporu ğüşıöç tablo.xlsx");
        std::fs::copy(fixture("tablo.xlsx"), &p).unwrap();
        inputs.push(p);
    }
    let r = run(&inputs, LONG);
    assert_eq!(codes(&r), vec!["written"; inputs.len()]);
    for (src, o) in inputs.iter().zip(&r.outcomes) {
        assert_eq!(written(o), src.with_extension("pdf"));
    }
}

fn mixed(t: &Tmp) -> Vec<PathBuf> {
    stage(t, &["metin.docx", "tablo.xlsx", "sunum.pptx", "eski.doc", "sifreli.docx", "bos.xlsx"])
}

#[test]
fn no_leftover_processes() {
    let _g = serial();
    if !(have(OfficeKind::Word) && have(OfficeKind::Excel) && have(OfficeKind::PowerPoint)) {
        return;
    }
    let before = office_procs();
    let t = Tmp::new("mixed");
    let r = run(&mixed(&t), LONG);
    assert_eq!(codes(&r), vec!["written", "written", "written", "written", "office_encrypted", "office_empty"]);
    assert_no_new_office(&before);
}

#[test]
fn cancel_leaves_no_office() {
    let _g = serial();
    if !(have(OfficeKind::Word) && have(OfficeKind::Excel)) {
        return;
    }
    let before = office_procs();
    let t = Tmp::new("cancel");
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let inputs = stage(&t, &["metin.docx", "tablo.xlsx", "eski.doc"]);
    let r = convert_office(&inputs, None, &cmd(), LONG, &cancel, move |p| {
        if p == (OfficeProgress::Started { file: 0 }) {
            // Word başlatılıp iş sürerken iptal.
            let c = c2.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                c.store(true, Relaxed);
            });
        }
    });
    assert!(r.cancelled);
    assert_no_new_office(&before);
}

#[test]
fn timeout_leaves_no_office() {
    let _g = serial();
    if !have(OfficeKind::Excel) {
        return;
    }
    let before = office_procs();
    let t = Tmp::new("timeout");
    let r = run(&stage(&t, &["tablo.xlsx"]), Duration::from_secs(1));
    assert_eq!(codes(&r), vec!["office_timeout"]);
    assert_no_new_office(&before);
}

/// Kullanıcı rolündeki Office'i ayrı bir pwsh sürecinde tutar; test komut gönderir, o yanıtlar.
struct UserOffice {
    child: std::process::Child,
    rx: std::sync::mpsc::Receiver<String>,
}

impl UserOffice {
    fn start(script: &str) -> UserOffice {
        let path = std::env::temp_dir().join(format!("yd-user-{}-{}.ps1", std::process::id(), script.len()));
        std::fs::write(&path, script).unwrap();
        let mut child = Command::new("pwsh")
            .args(["-NoProfile", "-File"])
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(l);
            }
        });
        UserOffice { child, rx }
    }

    fn line(&self) -> String {
        self.rx.recv_timeout(Duration::from_secs(90)).expect("kullanıcı Office'i yanıt vermedi")
    }

    fn ask(&mut self, cmd: &str) -> String {
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{cmd}").unwrap();
        stdin.flush().unwrap();
        self.line()
    }

    fn finish(mut self) {
        let _ = self.ask("quit");
    }
}

impl Drop for UserOffice {
    /// Test düşse bile kendi başlattığı Office kapansın.
    fn drop(&mut self) {
        if let Some(stdin) = self.child.stdin.as_mut() {
            let _ = writeln!(stdin, "quit");
            let _ = stdin.flush();
        }
        let _ = self.child.wait();
    }
}

const USER_WORD: &str = r#"
$w = New-Object -ComObject Word.Application
$w.Visible = $false
$d = $w.Documents.Add()
$d.Content.Text = 'KULLANICI-METNI'
'ready'
while ($true) {
  $c = [Console]::In.ReadLine()
  if ($c -eq 'check') { "$($w.Documents.Count)|$($w.Documents.Item(1).Content.Text.Trim())|$($w.Documents.Item(1).Saved)" }
  if ($c -eq 'quit') { $w.Quit(0); 'bye'; break }
}
"#;

#[test]
fn user_word_untouched() {
    let _g = serial();
    if !have(OfficeKind::Word) {
        return;
    }
    // Zaten açık bir Word varsa ona dokunmamak için bu test atlanır.
    if office_procs().iter().any(|(n, _)| n == "WINWORD.EXE") {
        eprintln!("atlandı: Word zaten çalışıyor");
        return;
    }
    let mut user = UserOffice::start(USER_WORD);
    assert_eq!(user.line(), "ready");
    let mine: Vec<u32> = office_procs().into_iter().filter(|(n, _)| n == "WINWORD.EXE").map(|(_, p)| p).collect();
    assert_eq!(mine.len(), 1, "kullanıcı Word'ü tek süreç olmalı");
    let before_check = user.ask("check");
    assert!(before_check.starts_with("1|KULLANICI-METNI|"), "{before_check}");

    let t = Tmp::new("userword");
    let normal = run(&stage(&t, &["metin.docx"]), LONG);
    assert_eq!(codes(&normal), vec!["written"]);
    let timed = run(&stage(&t, &["eski.doc"]), Duration::from_secs(1));
    assert_eq!(codes(&timed), vec!["office_timeout"]);

    assert!(office_procs().iter().any(|(n, p)| n == "WINWORD.EXE" && *p == mine[0]), "kullanıcı Word'ü öldü");
    assert_eq!(user.ask("check"), before_check);
    user.finish();
}

/// Kullanıcı rolündeki PowerPoint: `open` verilirse o dosya açık tutulur, yoksa yeni bir sunu.
/// `suspend`/`resume` PowerPoint sürecini dondurup çözer (yanıtsız PowerPoint denemesi).
fn user_ppt_script(open: Option<&Path>) -> String {
    let make = match open {
        Some(p) => format!("$pres = $p.Presentations.Open('{}', 0, 0, 0)", p.display()),
        None => "$pres = $p.Presentations.Add(0); $s = $pres.Slides.AddSlide(1, $pres.SlideMaster.CustomLayouts.Item(2)); $s.Shapes.Item(1).TextFrame.TextRange.Text = 'KULLANICI-SUNUSU'".into(),
    };
    r#"
Add-Type -MemberDefinition '[DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr h); [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr h);' -Name N -Namespace W
$p = New-Object -ComObject PowerPoint.Application
@MAKE@
"ready|$($p.DisplayAlerts)|$($p.AutomationSecurity)"
while ($true) {
  $c = [Console]::In.ReadLine()
  if ($c -eq 'check') { "$($p.Presentations.Count)|$($p.DisplayAlerts)|$($p.AutomationSecurity)|$($pres.Slides.Item(1).Shapes.Item(1).TextFrame.TextRange.Text)" }
  if ($c -eq 'suspend') { [void][W.N]::NtSuspendProcess((Get-Process POWERPNT).Handle); 'suspended' }
  if ($c -eq 'resume') { [void][W.N]::NtResumeProcess((Get-Process POWERPNT).Handle); 'resumed' }
  if ($c -eq 'quit') { try { [void][W.N]::NtResumeProcess((Get-Process POWERPNT).Handle) } catch {}; $pres.Saved = -1; $pres.Close(); $p.Quit(); 'bye'; break }
}
"#
    .replace("@MAKE@", &make)
}

#[test]
fn user_powerpoint_untouched() {
    let _g = serial();
    if !(have(OfficeKind::PowerPoint)) {
        return;
    }
    if ppt_running() {
        eprintln!("atlandı: PowerPoint zaten çalışıyor");
        return;
    }
    let mut user = UserOffice::start(&user_ppt_script(None));
    let ready = user.line();
    let settings = ready.strip_prefix("ready|").expect(&ready).to_string();
    let mine: Vec<u32> = office_procs().into_iter().filter(|(n, _)| n == "POWERPNT.EXE").map(|(_, p)| p).collect();
    assert_eq!(mine.len(), 1);

    let t = Tmp::new("userppt");
    let r = run(&stage(&t, &["sifreli.pptx", "sunum.pptx"]), LONG);
    assert_eq!(codes(&r), vec!["office_encrypted", "written"]);
    let doc = open_pdf(written(&r.outcomes[1]));
    assert_eq!(doc.page_count(), 2);

    assert!(office_procs().iter().any(|(n, p)| n == "POWERPNT.EXE" && *p == mine[0]), "kullanıcı PowerPoint'i öldü");
    // Sunu açık, ayarlar eski değerinde.
    let want = format!("1|{settings}|KULLANICI-SUNUSU");
    assert_eq!(user.ask("check"), want);

    // İptal: yardımcı nazikçe kapanır, kendi açtığı sunuyu kapatır ve ayarları geri verir.
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let inputs = stage(&t, &["sunum.pptx"]);
    let r = convert_office(&inputs, None, &cmd(), LONG, &cancel, move |p| {
        // Hemen iptal: istek gönderilir, yardımcı iş ortasındayken stdin kapanır.
        if p == (OfficeProgress::Started { file: 0 }) {
            c2.store(true, Relaxed);
        }
    });
    assert!(r.cancelled);
    assert!(office_procs().iter().any(|(n, p)| n == "POWERPNT.EXE" && *p == mine[0]), "iptalde kullanıcı PowerPoint'i öldü");
    assert_eq!(user.ask("check"), want, "iptal kullanıcının PowerPoint'ini değiştirdi");
    user.finish();
}

#[test]
fn user_powerpoint_same_file_open_is_not_closed() {
    let _g = serial();
    if !have(OfficeKind::PowerPoint) {
        return;
    }
    if ppt_running() {
        eprintln!("atlandı: PowerPoint zaten çalışıyor");
        return;
    }
    let t = Tmp::new("sameppt");
    let file = stage(&t, &["sunum.pptx"]).remove(0);
    let mut user = UserOffice::start(&user_ppt_script(Some(&file)));
    assert!(user.line().starts_with("ready|"));
    let want = user.ask("check");
    assert!(want.starts_with("1|") && want.ends_with("|SLAYT-BIR"), "{want}");
    // Aynı dosya kullanıcının PowerPoint'inde açık: kopyası dönüştürülür, kullanıcının sunusu kapanmaz.
    let r = run(std::slice::from_ref(&file), LONG);
    assert_eq!(codes(&r), vec!["written"]);
    assert_eq!(open_pdf(written(&r.outcomes[0])).page_count(), 2);
    assert_eq!(user.ask("check"), want);
    user.finish();
}

#[test]
fn user_powerpoint_hung_is_unresponsive() {
    let _g = serial();
    if !have(OfficeKind::PowerPoint) {
        return;
    }
    if ppt_running() {
        eprintln!("atlandı: PowerPoint zaten çalışıyor");
        return;
    }
    let mut user = UserOffice::start(&user_ppt_script(None));
    assert!(user.line().starts_with("ready|"));
    std::env::set_var("YD_OFFICE_PPT_LIMIT_MS", "3000");
    assert_eq!(user.ask("suspend"), "suspended");
    let t = Tmp::new("hungppt");
    let start = Instant::now();
    let r = run(&stage(&t, &["sunum.pptx", "sunum.pptx"]), LONG);
    let took = start.elapsed();
    std::env::remove_var("YD_OFFICE_PPT_LIMIT_MS");
    assert_eq!(user.ask("resume"), "resumed");
    assert_eq!(codes(&r), vec!["office_unresponsive", "office_unresponsive"]);
    assert!(took < Duration::from_secs(40), "{took:?}");
    user.finish();
    // Ölen yardımcının askıdaki etkinleştirme isteği, sunucu kapanınca yeni bir PowerPoint doğurabilir. Yalnız
    // COM'la başlatılmış (`-Embedding`) olanlar bizimdir; kullanıcının elle başlattığına dokunulmaz.
    std::thread::sleep(Duration::from_secs(8));
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='POWERPNT.EXE'\" | Where-Object { $_.CommandLine -match '-Embedding' } | ForEach-Object { $_.ProcessId }"])
        .output()
        .unwrap();
    for pid in String::from_utf8_lossy(&out.stdout).split_whitespace() {
        let _ = Command::new("taskkill").args(["/PID", pid, "/F"]).output();
    }
}

#[test]
fn killed_office_is_gone_before_next_file() {
    let _g = serial();
    if !have(OfficeKind::PowerPoint) {
        return;
    }
    if ppt_running() {
        eprintln!("atlandı: PowerPoint zaten çalışıyor");
        return;
    }
    let before = office_procs();
    let t = Tmp::new("killwait");
    // Dönüşüm (~25-35 sn) sınırdan kat kat uzun, PowerPoint'in açılışı (~1 sn) kat kat kısa olmalı.
    let inputs = stage(&t, &["uzun-sunu.pptx", "uzun-sunu.pptx"]);
    let done = AtomicBool::new(false);
    let (r, seen) = std::thread::scope(|s| {
        // Yalnız izler: PowerPoint gerçekten başlamamışsa zaman aşımı bir şey kanıtlamaz.
        let watch = s.spawn(|| {
            let mut seen = BTreeSet::new();
            while !done.load(Relaxed) {
                seen.extend(office_procs().difference(&before).filter(|(n, _)| n == "POWERPNT.EXE").cloned());
                std::thread::sleep(Duration::from_millis(100));
            }
            seen
        });
        let r = run(&inputs, Duration::from_secs(5));
        done.store(true, Relaxed);
        (r, watch.join().unwrap())
    });
    assert_eq!(seen.len(), 2, "iki dosyada da PowerPoint başlamalıydı: {seen:?}");
    assert_eq!(codes(&r), vec!["office_timeout", "office_timeout"]);
    assert_no_new_office(&before);
}
