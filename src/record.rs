use crate::{
    audio::{clock, mix, Apartment, Sound, Track},
    media::{command, encoder, io, probe, run, Outcome},
    screen::Target,
};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};

fn capture(target: Target, gpu: bool) -> Outcome<Command> {
    let rect = target.bounds()?;
    let mut cmd = encoder()?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::null());
    let graphics = match target {
        Target::Window { handle, .. } => Some(format!("hwnd={handle}:capture_border=1")),
        Target::Monitor(id) => Some(format!("hmonitor={id}")),
        _ => None,
    };
    if let Some(src) = graphics {
        let conversion = if gpu {
            ""
        } else {
            ",hwdownload,format=bgra,format=yuv420p"
        };
        let filter=format!("gfxcapture={src}:dup_frames=1:max_framerate=30:width=-2:height=-2:resize_mode=scale_aspect{conversion}");
        cmd.args(["-filter_complex", &filter]);
    } else {
        cmd.args([
            "-f",
            "gdigrab",
            "-probesize",
            "32",
            "-framerate",
            "30",
            "-offset_x",
            &rect.x.to_string(),
            "-offset_y",
            &rect.y.to_string(),
            "-video_size",
            &format!("{}x{}", rect.w, rect.h),
            "-i",
            "desktop",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
        ]);
    }
    cmd.args(["-r", "30", "-fps_mode", "cfr"]);
    if gpu {
        let codec = if rect.w > 4096 || rect.h > 4096 {
            "hevc_nvenc"
        } else {
            "h264_nvenc"
        };
        cmd.args([
            "-c:v", codec, "-preset", "p2", "-tune", "ll", "-rc", "vbr", "-cq", "21", "-b:v", "0",
            "-bf", "0",
        ]);
        if codec == "hevc_nvenc" {
            cmd.args(["-tag:v", "hvc1"]);
        }
    } else {
        cmd.args(["-c:v", "libx264", "-preset", "ultrafast", "-crf", "20"]);
    }
    cmd.args([
        "-an",
        "-movflags",
        "+frag_keyframe+empty_moov+default_base_moof",
        "-g",
        "60",
    ]);
    Ok(cmd)
}

struct Session {
    child: Child,
    log: PathBuf,
}
impl Session {
    fn start(target: Target, path: &Path, gpu: bool) -> Outcome<Self> {
        let log = path.with_extension("log");
        let child = capture(target, gpu)?
            .arg(path)
            .stderr(File::create(&log).map_err(io)?)
            .spawn()
            .map_err(io)?;
        Ok(Self { child, log })
    }
    fn error(&self) -> String {
        match fs::read_to_string(&self.log) {
            Ok(text) if text.contains("dup_frames") || text.contains("No such filter") => "Uppdatera FFmpeg till en version med gfxcapture och dup_frames. Se installationsguiden för Glimt.".into(),
            Ok(text) if !text.is_empty() => text.chars().take(500).collect(),
            _ => "Ingen video togs emot. Kontrollera vald källa och FFmpeg.".into(),
        }
    }
    fn stop(&mut self) -> Outcome<()> {
        if self.child.try_wait().map_err(io)?.is_none() {
            if let Some(mut stdin) = self.child.stdin.take() {
                if let Err(e) = stdin.write_all(b"q\n") {
                    if e.kind() != std::io::ErrorKind::BrokenPipe {
                        return Err(io(e));
                    }
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait().map_err(io)? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(self.error())
                };
            }
            if Instant::now() >= deadline {
                return Err(
                    "Videokällan svarar inte. Kontrollera FFmpeg-versionen och försök igen.".into(),
                );
            }
            sleep(Duration::from_millis(12));
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            if let Err(e) = self.child.kill() {
                eprintln!("Kunde inte stoppa FFmpeg: {e}");
            }
            if let Err(e) = self.child.wait() {
                eprintln!("Kunde inte invänta FFmpeg: {e}");
            }
        }
        if let Err(e) = fs::remove_file(&self.log) {
            eprintln!("Logg: {e}");
        }
    }
}

struct TempAudio(Vec<PathBuf>);
impl Drop for TempAudio {
    fn drop(&mut self) {
        for path in &self.0 {
            if let Err(e) = fs::remove_file(path) {
                eprintln!("Ljudfil: {e}");
            }
        }
    }
}

pub fn record(
    target: Target,
    sound: Sound,
    output: &Path,
    stop: &AtomicBool,
    started: impl FnOnce(),
) -> Outcome<()> {
    command("ffprobe.exe")?;
    let _com = Apartment::init()?;
    let temp = output.with_extension("video.mp4");
    if output.exists() || temp.exists() {
        return Err("Filnamnet används redan.".into());
    }
    let mut files = TempAudio(Vec::new());
    let mut tracks = Vec::new();
    let epoch = clock();
    for (enabled, mic, ext) in [
        (sound.desktop, false, "system.pcm"),
        (sound.mic, true, "mic.pcm"),
    ] {
        if enabled {
            let path = output.with_extension(ext);
            tracks.push(Track::start(mic, path.clone(), epoch)?);
            files.0.push(path);
        }
    }
    let mut process = Session::start(target, &temp, true)?;
    let mut gpu = true;
    let mut notify = Some(started);
    let mut launch = Instant::now();
    loop {
        for track in &mut tracks {
            track.drain()?;
        }
        if let Some(status) = process.child.try_wait().map_err(io)? {
            if !status.success()
                && gpu
                && launch.elapsed() < Duration::from_secs(3)
                && !stop.load(Ordering::Acquire)
            {
                drop(process);
                process = Session::start(target, &temp, false)?;
                gpu = false;
                launch = Instant::now();
                continue;
            }
            if !status.success() {
                return Err(process.error());
            }
            break;
        }
        if launch.elapsed() >= Duration::from_millis(350) {
            if let Some(start) = notify.take() {
                start();
            }
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        sleep(Duration::from_millis(10));
    }
    let end = clock();
    for track in tracks {
        track.finish(end)?;
    }
    process.stop()?;
    let clip = probe(&temp)?;
    if files.0.is_empty() {
        return fs::rename(&temp, output).map_err(io);
    }
    let elapsed = (end - epoch) as f64 / 10_000_000.;
    let trim = (elapsed - clip.duration).max(0.);
    let mut cmd = encoder()?;
    cmd.arg("-i")
        .arg(&temp)
        .args(["-map", "0:v:0", "-c:v", "copy"]);
    mix(&mut cmd, &files.0, trim, clip.duration);
    run(cmd.arg(output))
        .map_err(|e| format!("{e}\nVideon utan ljud finns i {}", temp.display()))?;
    fs::remove_file(temp).map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_tones_survive_mix() {
        let dir = PathBuf::from("target").join(format!("mix-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let paths = [dir.join("a.pcm"), dir.join("b.pcm")];
        for (freq, path) in [440, 880].iter().zip(&paths) {
            run(encoder()
                .unwrap()
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=f={freq}:d=1"),
                    "-f",
                    "s16le",
                    "-ar",
                    "48000",
                    "-ac",
                    "2",
                ])
                .arg(path))
            .unwrap();
        }
        let file = dir.join("mix.m4a");
        let mut cmd = encoder().unwrap();
        cmd.args(["-f", "lavfi", "-i", "color=s=128x72:d=1"]);
        mix(&mut cmd, &paths, 0., 1.);
        run(cmd.arg(&file)).unwrap();
        let decoded = encoder()
            .unwrap()
            .arg("-i")
            .arg(file)
            .args(["-f", "f32le", "-ac", "1", "-ar", "48000", "pipe:1"])
            .output()
            .unwrap();
        assert!(decoded.status.success());
        for frequency in [440., 880.] {
            let correlation: f32 = decoded
                .stdout
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let phase = i as f32 * std::f32::consts::TAU * frequency / 48000.;
                    phase.sin() * f32::from_le_bytes(*b)
                })
                .sum();
            assert!(
                correlation.abs() / 48000. > 0.02,
                "tone {frequency}: {correlation}"
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
