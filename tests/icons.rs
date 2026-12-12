use glimt::screen::wide;
use std::ptr::{null_mut, without_provenance};
use windows_sys::Win32::{
    Foundation::FreeLibrary, System::LibraryLoader::*, UI::WindowsAndMessaging::RT_GROUP_ICON,
};

#[test]
fn native_icon_sizes_include_175_percent_and_explorer() {
    unsafe {
        let module = LoadLibraryExW(
            wide(env!("CARGO_BIN_EXE_glimt")).as_ptr(),
            null_mut(),
            LOAD_LIBRARY_AS_DATAFILE,
        );
        assert!(!module.is_null());
        let res = FindResourceW(module, without_provenance(101), RT_GROUP_ICON);
        assert!(!res.is_null());
        let buf = std::slice::from_raw_parts(
            LockResource(LoadResource(module, res)).cast::<u8>(),
            SizeofResource(module, res) as usize,
        );
        let widths: Vec<u8> = buf[6..].chunks(14).map(|entry| entry[0]).collect();
        FreeLibrary(module);
        for size in [16, 28, 32, 49, 56, 64, 128, 0] {
            assert!(widths.contains(&size), "missing {size}, got {widths:?}");
        }
    }
}
#[test]
fn executable_declares_per_monitor_v2() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_glimt")).unwrap();
    let setting = b">PerMonitorV2<";
    assert!(exe.windows(setting.len()).any(|bytes| bytes == setting));
}
