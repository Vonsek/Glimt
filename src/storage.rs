use crate::media::{io, Outcome};
use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    core::w,
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::*,
        UI::Shell::*,
    },
};

fn config() -> Outcome<PathBuf> {
    let appdata = std::env::var_os("LOCALAPPDATA").ok_or("Missing LocalAppData.")?;
    Ok(PathBuf::from(appdata).join("Glimt").join("folder.txt"))
}
fn read(file: &Path) -> Outcome<Option<PathBuf>> {
    match fs::read_to_string(file) {
        Ok(value) if Path::new(&value).is_absolute() => Ok(Some(PathBuf::from(value))),
        Ok(_) => Err("Invalid save folder. Choose a new folder.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}
pub fn load() -> Outcome<Option<PathBuf>> {
    read(&config()?)
}
fn write(config: &Path, folder: &Path) -> Outcome<()> {
    fs::create_dir_all(config.parent().ok_or("Missing settings directory.")?).map_err(io)?;
    fs::write(config, folder.to_str().ok_or("Invalid folder name.")?).map_err(io)
}

pub fn choose(owner: usize) -> Outcome<Option<PathBuf>> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
    }
    let result = pick(owner);
    unsafe {
        CoUninitialize();
    }
    match result {
        Ok(path) => {
            write(&config()?, &path)?;
            Ok(Some(path))
        }
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
fn pick(owner: usize) -> windows::core::Result<PathBuf> {
    unsafe {
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
        picker.SetTitle(w!("Save screenshots and recordings to"))?;
        picker.SetOkButtonLabel(w!("Choose folder"))?;
        picker.Show(Some(HWND(owner as _)))?;
        let name = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let folder = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0.cast()));
        Ok(folder)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persistent_folder_for_both_media_types() {
        let dir = std::env::current_dir()
            .unwrap()
            .join(format!("target/location-{}", std::process::id()));
        let config = dir.join("folder.txt");
        let target = dir.join("Mina klipp å");
        write(&config, &target).unwrap();
        let recovered = read(&config).unwrap().unwrap();
        assert_eq!(target, recovered);
        for video in [true, false] {
            assert_eq!(
                crate::screen::new_path(video, Some(&recovered))
                    .unwrap()
                    .parent(),
                Some(target.as_path())
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
