//! UDF `sign.sgn` (PKCS#7/CMS, DER) içindeki imzacı bilgisi. Yalnız gösterim: imza, zincir ya da iptal DOĞRULANMAZ.
//! Okuma yalnız iletinin kendi bellek içi sertifika deposundan yapılır; sistem depolarına dokunulmaz.

use super::render::UdfMeta;
use crate::error::CoreError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UdfSigner {
    pub name: String,
    pub issuer: String,
    /// Yerel saatle "dd.MM.yyyy HH:mm".
    pub signed_at: Option<String>,
    utc: Option<(i32, u32, u32, u32, u32)>,
}

impl UdfSigner {
    /// (yıl, ay, gün, saat, dakika), UTC.
    pub fn signed_at_utc(&self) -> Option<(i32, u32, u32, u32, u32)> {
        self.utc
    }
}

pub fn udf_meta(signers: &[UdfSigner], verify_code: Option<&str>) -> UdfMeta {
    let verify_code = verify_code.filter(|c| !c.is_empty());
    if signers.is_empty() {
        return UdfMeta { verify_code: verify_code.map(str::to_string), ..Default::default() };
    }
    let mut parts: Vec<String> = signers
        .iter()
        .map(|s| match &s.signed_at {
            Some(t) => format!("{} {}", s.name, t),
            None => s.name.clone(),
        })
        .collect();
    if let Some(code) = verify_code {
        parts.push(format!("Doğrulama kodu: {code}"));
    }
    UdfMeta {
        subject: Some("E-imzalı UDF'den çevrildi; imza PDF'te geçerli değildir".into()),
        keywords: Some(parts.join("; ")),
        verify_code: verify_code.map(str::to_string),
    }
}

#[cfg(windows)]
pub fn read_signers(sgn: &[u8]) -> Result<Vec<UdfSigner>, CoreError> {
    imp::read_signers(sgn).ok_or(CoreError::UdfOpenFailed)
}

#[cfg(not(windows))]
pub fn read_signers(_sgn: &[u8]) -> Result<Vec<UdfSigner>, CoreError> {
    Err(CoreError::UdfOpenFailed)
}

#[cfg(windows)]
mod imp {
    use super::UdfSigner;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Security::Cryptography::*;
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    const ENC: u32 = 0x1 | 0x10000; // X509_ASN_ENCODING | PKCS_7_ASN_ENCODING

    struct Msg(*mut c_void);
    impl Drop for Msg {
        fn drop(&mut self) {
            unsafe { let _ = CryptMsgClose(Some(self.0)); }
        }
    }
    struct Store(HCERTSTORE);
    impl Drop for Store {
        fn drop(&mut self) {
            unsafe { let _ = CertCloseStore(Some(self.0), 0); }
        }
    }
    struct Cert(*const CERT_CONTEXT);
    impl Drop for Cert {
        fn drop(&mut self) {
            unsafe { let _ = CertFreeCertificateContext(Some(self.0)); }
        }
    }

    /// 8 baytlık hizalı kopya; içindeki işaretçiler bu arabelleğe (ve ileti açık olduğu sürece iletiye) işaret eder, arabellek yaşadıkça geçerlidir.
    unsafe fn param_aligned(msg: &Msg, kind: u32, index: u32) -> Option<Vec<u64>> {
        let mut len = 0u32;
        CryptMsgGetParam(msg.0, kind, index, None, &mut len).ok()?;
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        CryptMsgGetParam(msg.0, kind, index, Some(buf.as_mut_ptr() as *mut c_void), &mut len).ok()?;
        Some(buf)
    }

    unsafe fn name(cert: &Cert, flags: u32) -> String {
        let n = CertGetNameStringW(cert.0, CERT_NAME_SIMPLE_DISPLAY_TYPE, flags, None, None);
        let mut buf = vec![0u16; n as usize];
        let n = CertGetNameStringW(cert.0, CERT_NAME_SIMPLE_DISPLAY_TYPE, flags, None, Some(&mut buf));
        String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)])
    }

    unsafe fn signing_time(info: &CMSG_SIGNER_INFO) -> Option<FILETIME> {
        if info.AuthAttrs.cAttr == 0 || info.AuthAttrs.rgAttr.is_null() {
            return None;
        }
        let attrs = std::slice::from_raw_parts(info.AuthAttrs.rgAttr, info.AuthAttrs.cAttr as usize);
        for a in attrs {
            if a.pszObjId.is_null() || a.pszObjId.as_bytes() != b"1.2.840.113549.1.9.5" || a.cValue == 0 || a.rgValue.is_null() {
                continue;
            }
            let blob = &*a.rgValue;
            if blob.pbData.is_null() {
                continue;
            }
            let enc = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize);
            let mut ft = FILETIME::default();
            let mut len = std::mem::size_of::<FILETIME>() as u32;
            CryptDecodeObject(
                CERT_QUERY_ENCODING_TYPE(ENC),
                X509_CHOICE_OF_TIME,
                enc,
                0,
                Some(&mut ft as *mut _ as *mut c_void),
                &mut len,
            )
            .ok()?;
            return Some(ft);
        }
        None
    }

    /// Önce gömülü içerikli, olmazsa ayrık (detached) ileti olarak açar: UYAP imzaları ayrıktır.
    pub(super) fn read_signers(sgn: &[u8]) -> Option<Vec<UdfSigner>> {
        read_with(sgn, 0).or_else(|| read_with(sgn, 0x4 /* CMSG_DETACHED_FLAG */))
    }

    fn read_with(sgn: &[u8], flags: u32) -> Option<Vec<UdfSigner>> {
        unsafe {
            let msg = CryptMsgOpenToDecode(ENC, flags, 0, None, None, None);
            if msg.is_null() {
                return None;
            }
            let msg = Msg(msg);
            CryptMsgUpdate(msg.0, Some(sgn), true).ok()?;
            let mut kind = 0u32;
            let mut klen = 4u32;
            CryptMsgGetParam(msg.0, CMSG_TYPE_PARAM, 0, Some(&mut kind as *mut _ as *mut c_void), &mut klen).ok()?;
            if kind != CMSG_SIGNED.0 {
                return None;
            }
            let mut count = 0u32;
            let mut clen = 4u32;
            CryptMsgGetParam(msg.0, CMSG_SIGNER_COUNT_PARAM, 0, Some(&mut count as *mut _ as *mut c_void), &mut clen).ok()?;
            let store = CertOpenStore(CERT_STORE_PROV_MSG, CERT_QUERY_ENCODING_TYPE(ENC), None, CERT_OPEN_STORE_FLAGS(0), Some(msg.0 as *const c_void)).ok()?;
            let store = Store(store);
            let mut out = Vec::new();
            for i in 0..count {
                let ci = param_aligned(&msg, CMSG_SIGNER_CERT_INFO_PARAM, i)?;
                let ctx = CertGetSubjectCertificateFromStore(store.0, CERT_QUERY_ENCODING_TYPE(ENC), ci.as_ptr() as *const CERT_INFO);
                if ctx.is_null() {
                    return None;
                }
                let cert = Cert(ctx);
                let si = param_aligned(&msg, CMSG_SIGNER_INFO_PARAM, i)?;
                let ft = signing_time(&*(si.as_ptr() as *const CMSG_SIGNER_INFO));
                let (mut utc, mut local) = (None, None);
                if let Some(ft) = ft {
                    let mut st = SYSTEMTIME::default();
                    if FileTimeToSystemTime(&ft, &mut st).is_ok() {
                        utc = Some((st.wYear as i32, st.wMonth as u32, st.wDay as u32, st.wHour as u32, st.wMinute as u32));
                        let mut lt = SYSTEMTIME::default();
                        if SystemTimeToTzSpecificLocalTime(None, &st, &mut lt).is_ok() {
                            local = Some(format!("{:02}.{:02}.{} {:02}:{:02}", lt.wDay, lt.wMonth, lt.wYear, lt.wHour, lt.wMinute));
                        }
                    }
                }
                out.push(UdfSigner { name: name(&cert, 0), issuer: name(&cert, CERT_NAME_ISSUER_FLAG), signed_at: local, utc });
            }
            Some(out)
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sgn(name: &str) -> Vec<u8> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/udf-sentetik").join(name);
        super::super::read_package(&p).unwrap().sign.unwrap()
    }

    #[test]
    fn two_signers() {
        let s = read_signers(&sgn("iki-imzali.udf")).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "Mehmet Demir");
        assert_eq!(s[1].name, "Zeynep Kaya");
        assert_eq!(s[0].issuer, "Örnek Elektronik Sertifika Hizmet Sağlayıcı");
        assert_eq!(s[0].signed_at_utc(), Some((2026, 5, 7, 11, 32)));
        assert_eq!(s[1].signed_at_utc(), Some((2026, 5, 7, 12, 5)));
        let t = s[0].signed_at.as_deref().unwrap().as_bytes();
        assert!(t.len() == 16 && t[2] == b'.' && t[5] == b'.' && t[10] == b' ' && t[13] == b':');
    }

    #[test]
    fn two_signers_detached() {
        let s = read_signers(&sgn("iki-imzali-ayrik.udf")).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "Mehmet Demir");
        assert_eq!(s[1].name, "Zeynep Kaya");
        assert_eq!(s[0].issuer, "Örnek Elektronik Sertifika Hizmet Sağlayıcı");
        assert_eq!(s[0].signed_at_utc(), Some((2026, 5, 7, 11, 32)));
        assert_eq!(s[1].signed_at_utc(), Some((2026, 5, 7, 12, 5)));
    }

    #[test]
    fn garbage_fails() {
        assert!(read_signers(&sgn("imza-bozuk.udf")).is_err());
    }

    #[test]
    fn meta_text() {
        let s = |n: &str, t: &str| UdfSigner { name: n.into(), issuer: "V".into(), signed_at: Some(t.into()), utc: None };
        let m = udf_meta(&[s("A B", "07.05.2026 14:32"), s("C D", "07.05.2026 15:05")], Some("XYZ"));
        assert_eq!(m.subject.as_deref(), Some("E-imzalı UDF'den çevrildi; imza PDF'te geçerli değildir"));
        assert_eq!(m.keywords.as_deref(), Some("A B 07.05.2026 14:32; C D 07.05.2026 15:05; Doğrulama kodu: XYZ"));
        assert_eq!(udf_meta(&[s("A B", "t")], Some("")).keywords.as_deref(), Some("A B t"));
        let e = udf_meta(&[], Some("XYZ"));
        assert!(e.subject.is_none() && e.keywords.is_none());
        // Doğrulama kodu imzacı olmasa da taşınır (QR).
        assert_eq!(e.verify_code.as_deref(), Some("XYZ"));
        assert_eq!(m.verify_code.as_deref(), Some("XYZ"));
    }
}
