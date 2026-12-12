//! Windows may acknowledge RegisterHotKey(VK_SNAPSHOT) but still launch Snipping Tool.
//! Keep the callback separate from capture and rendering. Only plain Print Screen
//! is handled. No keystrokes are stored or sent to the UI.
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
    static HELD:Cell<bool>=const {Cell::new(false)};
}
unsafe extern "system" fn print_screen(code: i32, message: usize, event: isize) -> isize {
    if code == HC_ACTION as i32 && (*(event as *const KBDLLHOOKSTRUCT)).vkCode == VK_SNAPSHOT as u32
    {
        if matches!(message as u32, WM_KEYUP | WM_SYSKEYUP) {
            if HELD.replace(false) {
                return 1;
            }
        } else if HELD.get() {
            return 1;
        } else if message as u32 == WM_KEYDOWN
            && [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
                .into_iter()
                .all(|vk| GetAsyncKeyState(vk as i32) >= 0)
            && PostMessageW(OWNER.get(), WM_HOTKEY, 1, 0) != 0
        {
            HELD.set(true);
            return 1;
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
