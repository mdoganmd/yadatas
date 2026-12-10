use crate::store::Backdrop;
use tauri::window::{Effect, EffectsBuilder};
use tauri::{Theme, Window};

fn window_effect(backdrop: Backdrop, build: u32) -> Option<Effect> {
    // Tauri 2.12.5 Windows efektinin sonucunu iletmez. Alt sınırlar window-vibrancy ile aynı.
    match backdrop {
        Backdrop::Acrylic if build >= 17763 => Some(Effect::Acrylic),
        _ => None,
    }
}

#[tauri::command]
pub fn set_window_backdrop(window: Window, backdrop: Backdrop, theme: Theme) -> Backdrop {
    if window.set_effects(None).is_err() {
        return Backdrop::Opaque;
    }
    let build = windows_build();
    let Some(effect) = window_effect(backdrop, build) else {
        #[cfg(windows)]
        if let Ok(system_theme) = window.theme() {
            set_immersive_theme(&window, system_theme, build);
        }
        return Backdrop::Opaque;
    };
    #[cfg(windows)]
    if !set_immersive_theme(&window, theme, build) {
        return Backdrop::Opaque;
    }
    if window
        .set_effects(EffectsBuilder::new().effect(effect).build())
        .is_ok()
    {
        backdrop
    } else {
        Backdrop::Opaque
    }
}

#[cfg(windows)]
fn set_immersive_theme(window: &Window, theme: Theme, build: u32) -> bool {
    use std::ffi::c_void;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            attribute: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
    }

    if build < 17763 {
        return false;
    }
    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    // Window::set_theme WebView2 temasını da sabitler. Burada yalnız DWM
    // özniteliği yazılır, böylece prefers-color-scheme Windows'u izleyebilir.
    let attribute = if build > 18985 { 20 } else { 19 };
    let dark = i32::from(theme == Theme::Dark);
    // SAFETY: HWND Tauri'den gelir; DWM bu öznitelik için 32 bit BOOL okur.
    unsafe {
        DwmSetWindowAttribute(
            hwnd.0,
            attribute,
            (&raw const dark).cast(),
            size_of::<i32>() as u32,
        ) >= 0
    }
}

#[cfg(windows)]
fn windows_build() -> u32 {
    #[repr(C)]
    struct OsVersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
    }

    let mut info = OsVersionInfo {
        size: std::mem::size_of::<OsVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    // SAFETY: RTL_OSVERSIONINFOW ile aynı yerleşim, boyut ve yazılabilir ömür.
    if unsafe { RtlGetVersion(&mut info) } == 0 {
        info.build
    } else {
        0
    }
}

#[cfg(not(windows))]
fn windows_build() -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enables_acrylic_on_supported_builds() {
        assert_eq!(window_effect(Backdrop::Opaque, 26100), None);
        assert_eq!(
            window_effect(Backdrop::Acrylic, 17763),
            Some(Effect::Acrylic)
        );
    }

    #[test]
    fn unsupported_builds_fall_back_to_opaque() {
        assert_eq!(window_effect(Backdrop::Acrylic, 17762), None);
        assert_eq!(window_effect(Backdrop::Acrylic, 0), None);
    }
}
