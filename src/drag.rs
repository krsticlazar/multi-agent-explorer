//! Works around a winit 0.30 bug: a window dragged to a monitor with another scale jumps back.
//!
//! With "Show window contents while dragging" off, Windows sends `WM_DPICHANGED` before it moves
//! the window. winit then takes the old monitor for the new one and pushes the window back there.

use std::cell::Cell;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect, MonitorFromWindow},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            SWP_NOMOVE, WINDOWPOS, WM_DPICHANGED, WM_NCDESTROY, WM_WINDOWPOSCHANGING,
        },
    },
};

const ID: usize = 1;

thread_local! {
    /// Where Windows wants the window, while winit handles a change that came before the move.
    static TARGET: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

pub fn install(window: &impl HasWindowHandle) {
    if let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|w| w.as_raw()) {
        // SAFETY: the live window of this thread; `hook` removes itself when it is destroyed.
        unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(hook), ID, 0) };
    }
}

unsafe extern "system" fn hook(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: Windows passes a valid `RECT` or `WINDOWPOS` with these two messages.
    unsafe {
        match message {
            WM_DPICHANGED => {
                let suggested = &*(lparam as *const RECT);
                let moved = MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST)
                    == MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
                TARGET.set((!moved).then_some((suggested.left, suggested.top)));
                let result = DefSubclassProc(window, message, wparam, lparam);
                TARGET.set(None);
                return result;
            }
            WM_WINDOWPOSCHANGING => {
                let position = &mut *(lparam as *mut WINDOWPOS);
                if position.flags & SWP_NOMOVE == 0
                    && let Some((x, y)) = TARGET.take()
                {
                    (position.x, position.y) = (x, y);
                }
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(window, Some(hook), ID);
            }
            _ => {}
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}
