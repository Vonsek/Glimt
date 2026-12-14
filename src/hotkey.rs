//! Windows may acknowledge RegisterHotKey(VK_SNAPSHOT) but still launch Snipping Tool.
//! Keep the callback separate from capture and rendering. Handle Print Screen
//! and keyboards that send Win + Shift + S. No keystrokes are stored or sent to the UI.
use std::{
    cell::Cell,
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

thread_local! {
    static OWNER:Cell<HWND>=const {Cell::new(null_mut())};
    static HELD:Cell<u32>=const {Cell::new(0)};
}
fn matches_shortcut(vk: u32, win: bool, shift: bool, ctrl: bool, alt: bool) -> bool {
    !ctrl
        && !alt
        && ((vk == VK_SNAPSHOT as u32 && !win && !shift) || (vk == VK_S as u32 && win && shift))
}

unsafe extern "system" fn print_screen(code: i32, message: usize, event: isize) -> isize {
    if code == HC_ACTION as i32 {
        let key = (*(event as *const KBDLLHOOKSTRUCT)).vkCode;
        if key == VK_SNAPSHOT as u32 || key == VK_S as u32 {
            if HELD.get() == key {
                if matches!(message as u32, WM_KEYUP | WM_SYSKEYUP) {
                    HELD.set(0);
                }
                return 1;
            }
            let down = |k: u16| GetAsyncKeyState(k as i32) < 0;
            if message as u32 == WM_KEYDOWN
                && matches_shortcut(
                    key,
                    down(VK_LWIN) || down(VK_RWIN),
                    down(VK_SHIFT),
                    down(VK_CONTROL),
                    down(VK_MENU),
                )
                && PostMessageW(OWNER.get(), WM_HOTKEY, 1, 0) != 0
            {
                HELD.set(key);
                if key == VK_S as u32 {
                    // Windows opens Start when Win is released with no other key seen in between.
                    // A key that nothing uses keeps the swallowed Win + Shift + S from doing that.
                    let mask = |flags| INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: 0xe8,
                                wScan: 0,
                                dwFlags: flags,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    let inputs = [mask(0), mask(KEYEVENTF_KEYUP)];
                    SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32);
                }
                return 1;
            }
        }
    }
    CallNextHookEx(null_mut(), code, message, event)
}
pub struct Shortcut {
    id: u32,
    worker: Option<thread::JoinHandle<()>>,
}
impl Shortcut {
    pub fn bind(owner: usize) -> Option<Self> {
        let (ready, rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("Print Screen".into())
            .spawn(move || unsafe {
                OWNER.set(owner as HWND);
                let mut msg = MSG::default();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                let hook = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(print_screen),
                    GetModuleHandleW(null()),
                    0,
                );
                if hook.is_null() {
                    return;
                }
                if ready.send(GetCurrentThreadId()).is_ok() {
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        DispatchMessageW(&msg);
                    }
                }
                UnhookWindowsHookEx(hook);
            })
            .ok()?;
        let id = rx.recv().ok()?;
        Some(Self {
            id,
            worker: Some(worker),
        })
    }
}
impl Drop for Shortcut {
    fn drop(&mut self) {
        if unsafe { PostThreadMessageW(self.id, WM_QUIT, 0, 0) } != 0 {
            if let Some(worker) = self.worker.take() {
                if worker.join().is_err() {
                    eprintln!("Print Screen worker failed.");
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_snipping_key_and_plain_print_screen() {
        assert!(matches_shortcut(VK_S.into(), true, true, false, false));
        assert!(matches_shortcut(
            VK_SNAPSHOT.into(),
            false,
            false,
            false,
            false
        ));
    }
    #[test]
    fn unrelated_chords_pass_through() {
        for mask in 0..16 {
            let args = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0, mask & 8 != 0);
            for (key, expected) in [(VK_S, mask == 3), (VK_SNAPSHOT, mask == 0), (VK_A, false)] {
                assert_eq!(
                    matches_shortcut(key.into(), args.0, args.1, args.2, args.3),
                    expected
                );
            }
        }
    }
}
