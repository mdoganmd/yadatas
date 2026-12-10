use crate::error::CoreError;
use crate::workspace::{Secret, Source};
use mupdf::pdf::document::{Encryption, ImageRewriteOptions, Permission};
use mupdf::pdf::{PdfDocument, PdfWriteOptions};
use mupdf::MetadataName;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressLevel {
    Light,
    Balanced,
    Strong,
}

impl CompressLevel {
    pub(crate) fn rewrite(self) -> Option<ImageRewriteOptions> {
        let (above_dpi, target_dpi, jpeg_quality) = match self {
            Self::Light => return None,
            Self::Balanced => (190, 150, 80),
            Self::Strong => (140, 110, 65),
        };
        Some(ImageRewriteOptions {
            above_dpi,
            target_dpi,
            jpeg_quality,
        })
    }
}

pub enum Security {
    Set {
        user_password: String,
        allow_print: bool,
        allow_copy: bool,
        allow_modify: bool,
    },
    Remove,
}

#[derive(Default)]
pub struct SaveOptions {
    pub compress: Option<CompressLevel>,
    pub security: Option<Security>,
}

impl SaveOptions {
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        match &self.security {
            Some(Security::Set { user_password, .. }) => validate_password(user_password),
            _ => Ok(()),
        }
    }
}

pub fn validate_password(password: &str) -> Result<(), CoreError> {
    if password.contains('\0') {
        return Err(CoreError::PasswordInvalid);
    }
    if password.len() > 127 {
        return Err(CoreError::PasswordTooLong);
    }
    Ok(())
}

const PRINT: Permission = Permission::PRINT.union(Permission::PRINT_HQ);
const MODIFY: Permission = Permission::MODIFY
    .union(Permission::ANNOTATE)
    .union(Permission::FORM)
    .union(Permission::ASSEMBLE);
const AES256: &str = "Standard V5 R6 256-bit AES";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocPermissions {
    pub print: bool,
    pub copy: bool,
    pub modify: bool,
}

impl Default for DocPermissions {
    fn default() -> Self {
        Self {
            print: true,
            copy: true,
            modify: true,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct EncryptionState {
    method: String,
    bits: u32,
    identity: [Vec<u8>; 5],
}

impl EncryptionState {
    pub(crate) fn read(doc: &PdfDocument) -> Result<Option<Self>, mupdf::Error> {
        let method = doc.metadata(MetadataName::Encryption)?;
        if method == "None" {
            return Ok(None);
        }
        let trailer = doc.trailer()?;
        let dict = trailer
            .get_dict("Encrypt")?
            .ok_or(mupdf::Error::InvalidPdfDocument)?;
        let bits = match dict.get_dict("P")? {
            Some(bits) if bits.is_int()? => bits.as_int()? as u32,
            _ => 0xffff_fffc,
        };
        // MuPDF sahip şifresiyle açılan belgede izin sorgusuna bütün izinleri döndürür.
        let mut identity = <[Vec<u8>; 5]>::default();
        for (key, bytes) in ["O", "U", "OE", "UE"].into_iter().zip(&mut identity) {
            if let Some(value) = dict.get_dict(key)? {
                *bytes = value.as_bytes()?;
            }
        }
        if let Some(id) = trailer
            .get_dict("ID")?
            .and_then(|ids| ids.get_array(0).transpose())
            .transpose()?
        {
            identity[4] = id.as_bytes()?;
        }
        Ok(Some(Self {
            method,
            bits,
            identity,
        }))
    }

    pub(crate) fn permissions(&self) -> DocPermissions {
        let bits = Permission::from_bits_truncate(self.bits);
        // Bir izin kutusu dosyadaki kendi bitini okur; yazım ek düzenleme bitlerini de ayarlar.
        DocPermissions {
            print: bits.contains(Permission::PRINT),
            copy: bits.contains(Permission::COPY),
            modify: bits.contains(Permission::MODIFY),
        }
    }
}

#[cfg(test)]
#[test]
fn permissions_read_independent_bits() {
    let mut state = EncryptionState {
        method: String::new(),
        bits: 0,
        identity: Default::default(),
    };
    for (bits, expected) in [
        (
            Permission::MODIFY,
            DocPermissions {
                print: false,
                copy: false,
                modify: true,
            },
        ),
        (
            Permission::ANNOTATE | Permission::FORM | Permission::ASSEMBLE | Permission::PRINT_HQ,
            DocPermissions {
                print: false,
                copy: false,
                modify: false,
            },
        ),
        (
            Permission::PRINT | Permission::COPY,
            DocPermissions {
                print: true,
                copy: true,
                modify: false,
            },
        ),
    ] {
        state.bits = bits.bits();
        assert_eq!(state.permissions(), expected);
    }
}

#[derive(Clone, Default)]
pub(crate) struct EncryptionPolicy {
    pub(crate) state: Option<EncryptionState>,
    pub(crate) password_required: bool,
    pub(crate) password: Option<Secret>,
    owner: Option<Secret>,
}

impl EncryptionPolicy {
    pub(crate) fn from_source(source: &Source) -> Self {
        Self {
            state: source.encryption.clone(),
            password_required: source.needs_password,
            password: source.password.clone(),
            owner: None,
        }
    }
}

pub(crate) enum OutputSecurity {
    Plain,
    Keep(EncryptionPolicy),
    Aes256 {
        password: Secret,
        owner: Secret,
        permissions: Permission,
    },
}

impl OutputSecurity {
    pub(crate) fn new(
        security: Option<Security>,
        keep: bool,
        policy: &EncryptionPolicy,
        base: Option<&EncryptionState>,
    ) -> Result<Self, CoreError> {
        match security {
            Some(Security::Remove) => Ok(Self::Plain),
            Some(Security::Set {
                user_password,
                allow_print,
                allow_copy,
                allow_modify,
            }) => {
                let password = Secret::from(user_password);
                validate_password(password.as_str())?;
                let mut permissions = Permission::ACCESSIBILITY;
                permissions.set(PRINT, allow_print);
                permissions.set(Permission::COPY, allow_copy);
                permissions.set(MODIFY, allow_modify);
                let bytes = mupdf::pdf::os_random_32()
                    .map_err(|_| CoreError::Internal("random generation failed".into()))?;
                let mut hex = String::with_capacity(64);
                for byte in bytes {
                    use std::fmt::Write;
                    write!(hex, "{byte:02x}").expect("String");
                }
                Ok(Self::Aes256 {
                    password,
                    owner: Secret::from(hex),
                    permissions,
                })
            }
            None if keep && policy.state.is_some() => {
                if policy.state.as_ref() == base {
                    return Ok(Self::Keep(policy.clone()));
                }
                // Geçmişteki taban farklı olabilir. Yalnız kendi kurduğumuz şifrelemeyi yeniden kurabiliriz.
                let (Some(owner), Some(state)) = (&policy.owner, &policy.state) else {
                    return Err(CoreError::EncryptionKeepFailed);
                };
                Ok(Self::Aes256 {
                    password: policy
                        .password
                        .clone()
                        .unwrap_or_else(|| Secret::from(String::new())),
                    owner: owner.clone(),
                    permissions: Permission::from_bits_truncate(state.bits),
                })
            }
            None => Ok(Self::Plain),
        }
    }

    pub(crate) fn options(&self, options: &mut PdfWriteOptions) {
        match self {
            Self::Plain => {
                options.set_encryption(Encryption::None);
            }
            Self::Keep(_) => {
                options.set_encryption(Encryption::Keep);
            }
            Self::Aes256 {
                password,
                owner,
                permissions,
            } => {
                options
                    .set_encryption(Encryption::Aes256)
                    .set_permissions(Permission::from_bits_truncate(permissions.bits()))
                    .set_user_password(password.as_str())
                    .set_owner_password(owner.as_str());
            }
        }
    }

    pub(crate) fn verify(&self, doc: &mut PdfDocument) -> Result<EncryptionPolicy, CoreError> {
        let error = || {
            if matches!(self, Self::Plain) {
                CoreError::VerifyFailed
            } else {
                CoreError::EncryptionKeepFailed
            }
        };
        let state = EncryptionState::read(doc).map_err(|_| error())?;
        let password_required = doc.needs_password().map_err(|_| error())?;
        let (password, owner, valid) = match self {
            Self::Plain => (None, None, state.is_none() && !password_required),
            Self::Keep(policy) => (
                policy.password.clone(),
                policy.owner.clone(),
                state == policy.state && password_required == policy.password_required,
            ),
            Self::Aes256 {
                password,
                owner,
                permissions,
            } => (
                Some(password.clone()),
                Some(owner.clone()),
                state.as_ref().is_some_and(|s| {
                    s.method == AES256 && s.bits == (permissions.bits() | 0xffff_f0c0)
                }) && password_required != password.as_str().is_empty(),
            ),
        };
        if !valid
            || (password_required
                && !doc
                    .authenticate(password.as_ref().map_or("", Secret::as_str))
                    .unwrap_or(false))
        {
            return Err(error());
        }
        Ok(EncryptionPolicy {
            state,
            password_required,
            password,
            owner,
        })
    }
}
