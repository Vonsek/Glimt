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

/// Recording choices that persist between launches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub rate: crate::record::FrameRate,
    pub quality: crate::quality::Quality,
    pub codec: Option<crate::encode::Codec>,
    pub mic: bool,
    pub system: bool,
}

impl Settings {
    fn path() -> Outcome<PathBuf> {
        Ok(config()?.with_file_name("settings.txt"))
    }
    pub fn parse(text: &str) -> Self {
        use crate::{encode::Codec, quality::Quality, record::FrameRate};
        let mut s = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "fps" => {
                    if let Some(r) = FrameRate::ALL
                        .into_iter()
                        .find(|r| r.fps().to_string() == value.trim())
                    {
                        s.rate = r;
                    }
                }
                "quality" => s.quality = Quality::from_key(value.trim()).unwrap_or_default(),
                "format" => {
                    s.codec = Codec::ALL
                        .into_iter()
                        .find(|c| c.label().eq_ignore_ascii_case(value.trim()))
                }
                "microphone" => s.mic = value.trim() == "on",
                "system_audio" => s.system = value.trim() == "on",
                _ => {}
            }
        }
        s
    }
    pub fn text(&self) -> String {
        let on = |b: bool| if b { "on" } else { "off" };
        format!(
            "fps={}\nquality={}\nformat={}\nmicrophone={}\nsystem_audio={}\n",
            self.rate.fps(),
            self.quality.key(),
            self.codec.map(|c| c.label()).unwrap_or("auto"),
            on(self.mic),
            on(self.system)
        )
    }
    pub fn load() -> Self {
        Self::path()
            .ok()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }
    pub fn save(&self) -> Outcome<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().ok_or("Missing settings directory.")?).map_err(io)?;
        fs::write(path, self.text()).map_err(io)
    }
}

#[cfg(test)]
mod settings_tests {
    use super::Settings;
    use crate::{encode::Codec, quality::Quality, record::FrameRate};
    #[test]
    fn settings_round_trip() {
        let s = Settings {
            rate: FrameRate::Fps120,
            quality: Quality::Best,
            codec: Some(Codec::Hevc),
            mic: true,
            system: false,
        };
        assert_eq!(Settings::parse(&s.text()), s);
        assert_eq!(Settings::parse("garbage"), Settings::default());
    }
}
