use crate::convert_cmds::ConvertState;
use crate::scan_cmds::ScanState;
use crate::pending::PendingPaths;
use crate::print::PrintState;
use crate::recovery::Recovery;
use crate::sessions::Sessions;
use crate::store::Store;
use crate::windows::{self, Windows};
use serde::{Deserialize, Serialize};
use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WindowState {
    pub maximized: bool,
    pub normal: WindowRect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl WindowRect {
    pub(crate) fn new(position: PhysicalPosition<i32>, size: PhysicalSize<u32>) -> Self {
        Self {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        }
    }

    pub fn has_valid_size(self) -> bool {
        // Windows, WM_SIZE ile boyutları 16 bit olarak bildirir.
        let range = 1..=u32::from(u16::MAX);
        range.contains(&self.width) && range.contains(&self.height)
    }
}

fn restored_rect(window: WindowRect, monitors: &[WindowRect]) -> Option<WindowRect> {
    const TITLE_STRIP_HEIGHT: u32 = 40;
    const MIN_VISIBLE_WIDTH: i64 = 100;

    if !window.has_valid_size() || window.height < TITLE_STRIP_HEIGHT {
        return None;
    }

    let (x, y) = (i64::from(window.x), i64::from(window.y));
    let right = x + i64::from(window.width);
    let title_bottom = y + i64::from(TITLE_STRIP_HEIGHT);
    let area = monitors.iter().find(|area| {
        let (left, top) = (i64::from(area.x), i64::from(area.y));
        let visible_width = right.min(left + i64::from(area.width)) - x.max(left);
        area.has_valid_size()
            && visible_width >= MIN_VISIBLE_WIDTH
            && y >= top
            && title_bottom <= top + i64::from(area.height)
    })?;

    if window.width <= area.width && window.height <= area.height {
        return Some(window);
    }

    let width = window.width.min(area.width);
    let height = window.height.min(area.height);
    let max_x = area.x.saturating_add((area.width - width) as i32);
    let max_y = area.y.saturating_add((area.height - height) as i32);
    Some(WindowRect {
        x: window.x.clamp(area.x, max_x),
        y: window.y.clamp(area.y, max_y),
        width,
        height,
    })
}

fn normal_rect(window: &WebviewWindow) -> Option<WindowRect> {
    let rect = WindowRect::new(window.inner_position().ok()?, window.inner_size().ok()?);
    rect.has_valid_size().then_some(rect)
}

fn outer_position_for_client(
    position: PhysicalPosition<i32>,
    inner: PhysicalPosition<i32>,
    outer: PhysicalPosition<i32>,
) -> PhysicalPosition<i32> {
    PhysicalPosition::new(
        position.x.saturating_sub(inner.x.saturating_sub(outer.x)),
        position.y.saturating_sub(inner.y.saturating_sub(outer.y)),
    )
}

pub(crate) fn set_client_rect(window: &WebviewWindow, rect: WindowRect) -> tauri::Result<()> {
    let position = PhysicalPosition::new(rect.x, rect.y);
    let moved = window.set_position(position);
    let resized = window.set_size(PhysicalSize::new(rect.width, rect.height));
    // Gölge çerçevesinin payı ekran ölçeğine bağlıdır; taşımadan sonra ölç.
    if let (Ok(inner), Ok(outer)) = (window.inner_position(), window.outer_position()) {
        let outer_position = outer_position_for_client(position, inner, outer);
        if outer_position != position {
            return moved.and(resized).and(window.set_position(outer_position));
        }
    }
    moved.and(resized)
}

fn observe(window: &WebviewWindow, last: Option<WindowState>, moved: bool) -> Option<WindowState> {
    // Tam ekran veya simge durumundayken son kullanılabilir pencere durumunu koru.
    if window.is_fullscreen().ok()? || window.is_minimized().ok()? {
        return None;
    }
    if window.is_maximized().ok()? {
        return last.map(|state| WindowState {
            maximized: true,
            ..state
        });
    }
    let normal = normal_rect(window)?;
    // Windows büyütürken taşıma olayı, boyut ve büyütme durumu kesinleşmeden gelebilir.
    let size_changed =
        last.is_some_and(|s| (s.normal.width, s.normal.height) != (normal.width, normal.height));
    (!moved || !size_changed).then_some(WindowState {
        maximized: false,
        normal,
    })
}

pub(crate) fn restore_and_track(window: &WebviewWindow) {
    let saved = window.state::<Store>().window_state();
    if let Some(rect) = saved.map(|state| state.normal) {
        let monitors: Vec<_> = window
            .available_monitors()
            .unwrap_or_default()
            .iter()
            .map(|monitor| {
                let area = monitor.work_area();
                WindowRect::new(area.position, area.size)
            })
            .collect();
        if let Some(rect) = restored_rect(rect, &monitors) {
            let _ = set_client_rect(window, rect);
        }
    }

    track(window);
    if saved.is_some_and(|state| state.maximized) {
        let windows = window.state::<Windows>();
        let mut state = windows.lock();
        if let Some(normal) = state.observed(window.label()).map(|state| state.normal) {
            state.observe(
                window.label(),
                WindowState {
                    maximized: true,
                    normal,
                },
            );
        }
        drop(state);
        let _ = window.maximize();
    }
}

pub(crate) fn track(window: &WebviewWindow) {
    if let Some(normal) = normal_rect(window) {
        window.state::<Windows>().lock().observe(
            window.label(),
            WindowState {
                maximized: false,
                normal,
            },
        );
    }
    let tracked = window.clone();
    window.on_window_event(move |event| {
        let windows = tracked.state::<Windows>();
        let label = tracked.label();
        match event {
            WindowEvent::Focused(true) => windows.lock().focus(label),
            WindowEvent::Moved(_)
            | WindowEvent::Resized(_)
            | WindowEvent::CloseRequested { .. } => {
                let last = windows.lock().observed(label);
                if let Some(state) = observe(&tracked, last, matches!(event, WindowEvent::Moved(_)))
                {
                    windows.lock().observe(label, state);
                }
            }
            // Kaydetme onayından sonraki destroy() da bu olayı üretir.
            WindowEvent::Destroyed => {
                if !windows.destroyed(label, &tracked.state::<PendingPaths>(), |state| {
                    let _ = tracked.state::<Store>().set_window_state(state);
                }) {
                    return;
                }
                cancel_destroyed_jobs(label, &tracked.state::<Sessions>(), &tracked.state::<ConvertState>());
                tracked.state::<ScanState>().cancel(label);
                let app = tracked.app_handle().clone();
                let label = label.to_owned();
                tauri::async_runtime::spawn_blocking(move || {
                    let pending = app.state::<PendingPaths>();
                    app.state::<Windows>().finish_destroyed(
                        &pending,
                        || {
                            app.state::<ConvertState>().cancel_and_wait(&label);
                            app.state::<ScanState>().cancel_and_wait(&label);
                            let ids = app.state::<Sessions>().close_owned(&label);
                            app.state::<Recovery>().forget_docs(&ids);
                            app.state::<PrintState>().cancel_docs(&ids);
                        },
                        |route| windows::dispatch(&app, route),
                    );
                });
            }
            _ => {}
        }
    });
}

pub(crate) fn cancel_destroyed_jobs(label: &str, sessions: &Sessions, convert: &ConvertState) {
    // OCR, kapanışı yarım sonucu saklayan kullanıcı iptalinden ayırır.
    sessions.close_ocr_owned(label);
    convert.cancel(label);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> WindowRect {
        WindowRect {
            x,
            y,
            width,
            height,
        }
    }

    fn visible_on_monitor(window: WindowRect, monitors: &[WindowRect]) -> bool {
        restored_rect(window, monitors).is_some()
    }

    #[test]
    fn visible_on_either_monitor_including_negative_coordinates() {
        let monitors = [rect(0, 0, 1920, 1080), rect(-1920, -200, 1920, 1080)];
        assert!(visible_on_monitor(rect(100, 50, 1280, 800), &monitors));
        assert!(visible_on_monitor(rect(-1800, -150, 1280, 800), &monitors));
        assert!(visible_on_monitor(rect(1700, 50, 1280, 800), &monitors));
    }

    #[test]
    fn disconnected_monitor_and_touching_edges_are_off_screen() {
        let monitor = rect(0, 0, 1920, 1080);
        assert!(!visible_on_monitor(rect(-1800, 0, 1280, 800), &[monitor]));
        assert!(!visible_on_monitor(rect(1920, 0, 1280, 800), &[monitor]));
        assert!(!visible_on_monitor(rect(0, 1080, 1280, 800), &[monitor]));
        assert!(!visible_on_monitor(rect(0, 0, 1280, 800), &[]));
    }

    #[test]
    fn only_bottom_ten_pixels_visible_is_off_screen() {
        let monitor = rect(0, 0, 1920, 1080);
        assert!(!visible_on_monitor(rect(100, -790, 1280, 800), &[monitor]));
    }

    #[test]
    fn title_strip_with_120_pixels_visible_is_on_screen() {
        let monitor = rect(0, 0, 1920, 1080);
        assert!(visible_on_monitor(rect(1800, 0, 1280, 800), &[monitor]));
    }

    #[test]
    fn title_strip_requires_both_minimum_dimensions_on_one_monitor() {
        let monitor = rect(0, 0, 1920, 1080);
        let neighbor = rect(0, -1080, 1920, 1080);
        assert!(visible_on_monitor(rect(1820, 1040, 1280, 800), &[monitor]));
        assert!(!visible_on_monitor(rect(1821, 1040, 1280, 800), &[monitor]));
        assert!(!visible_on_monitor(rect(1820, 1041, 1280, 800), &[monitor]));
        assert!(!visible_on_monitor(
            rect(100, -20, 1280, 800),
            &[monitor, neighbor]
        ));
    }

    #[test]
    fn oversized_saved_rect_shrinks_and_moves_inside_the_work_area() {
        let monitor = rect(-1600, 40, 1600, 860);
        assert_eq!(
            restored_rect(rect(-900, 240, 1800, 800), &[monitor]),
            Some(rect(-1600, 100, 1600, 800))
        );
        assert_eq!(
            restored_rect(rect(-1800, 80, 1280, 950), &[monitor]),
            Some(rect(-1600, 40, 1280, 860))
        );
    }

    #[test]
    fn position_accounts_for_the_native_frame_inset() {
        assert_eq!(
            outer_position_for_client(
                PhysicalPosition::new(-1600, 40),
                PhysicalPosition::new(-892, 241),
                PhysicalPosition::new(-900, 240),
            ),
            PhysicalPosition::new(-1608, 39)
        );
    }

    #[test]
    fn monitor_overlap_handles_large_coordinates_and_empty_rectangles() {
        let monitor = rect(i32::MAX - 100, 0, 1920, 1080);
        assert!(visible_on_monitor(
            rect(i32::MAX, 50, 1280, 800),
            &[monitor]
        ));
        assert!(!visible_on_monitor(rect(i32::MAX, 50, 0, 800), &[monitor]));
    }
}
