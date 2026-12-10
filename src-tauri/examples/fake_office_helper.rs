// Yalnız testler için: gerçek Office yerine kaynak dosya adına göre davranan sahte yardımcı.
use app_lib::office::protocol::{Reason, Reply, Request};
use std::io::{BufRead, Write};

fn send(r: Reply) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{}", serde_json::to_string(&r).unwrap());
    let _ = o.flush();
}

fn main() {
    // İlk argüman verilirse süreç numarası o dosyaya eklenir (testler başlatılan yardımcıları sayar).
    if let Some(p) = std::env::args().nth(1) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap();
        writeln!(f, "{}", std::process::id()).unwrap();
    }
    let mut left_open = false;
    for line in std::io::stdin().lock().lines() {
        let req: Request = serde_json::from_str(&line.unwrap()).unwrap();
        let name = req.src.file_name().unwrap().to_string_lossy().to_lowercase();
        let id = req.id;
        if name.starts_with("ok") {
            if name.starts_with("okslow") {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            std::fs::write(&req.dst, format!("%PDF-fake {}", std::process::id())).unwrap();
            send(Reply::Done { id });
        } else if name.starts_with("dup") {
            std::fs::write(&req.dst, b"%PDF-fake dup").unwrap();
            send(Reply::Done { id });
            send(Reply::Done { id });
        } else if name.starts_with("leftopen") {
            // Kullanıcının belge açtığı kopya: pid bildirilir, kapanışta `LeftOpen` söylenir.
            let pid: u32 = std::fs::read_to_string(&req.src).unwrap().trim().parse().unwrap();
            send(Reply::Pid { pid });
            std::fs::write(&req.dst, b"%PDF-fake leftopen").unwrap();
            send(Reply::Done { id });
            left_open = true;
        } else if name.starts_with("hold") {
            // dst açık kalır; öldürülene kadar silinemez.
            let _f = std::fs::File::create(&req.dst).unwrap();
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        } else if name.starts_with("enc") {
            send(Reply::Failed { id, reason: Reason::Encrypted });
        } else if name.starts_with("hang") {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        } else if name.starts_with("crash") {
            std::process::exit(3);
        } else if name.starts_with("pid") {
            let pid: u32 = std::fs::read_to_string(&req.src).unwrap().trim().parse().unwrap();
            send(Reply::Pid { pid });
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        } else if name.starts_with("pptstuck") {
            send(Reply::Failed { id, reason: Reason::Unresponsive });
            return;
        } else if name.starts_with("pptown") {
            send(Reply::Failed { id, reason: Reason::OwnUnresponsive });
            return;
        } else if name.starts_with("zero") {
            std::fs::write(&req.dst, b"").unwrap();
            send(Reply::Done { id });
        } else if name.starts_with("missing") {
            send(Reply::Failed { id, reason: Reason::WordMissing });
        }
    }
    if left_open {
        send(Reply::LeftOpen);
    }
}
