use crate::{
    audio::{clock, inputs, mix, Apartment, Sound, Track},
    media::{command, encoder, io, probe, run, Outcome},
    quality::Quality,
    screen::{monitors, Area, Target},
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameRate {
    Fps30 = 30,
    #[default]
    Fps60 = 60,
    Fps120 = 120,
}
impl FrameRate {
    pub const ALL: [Self; 3] = [Self::Fps30, Self::Fps60, Self::Fps120];
    pub fn fps(self) -> u32 {
        self as u32
    }
}

fn crop_source(area: Area, id: usize, screen: Area) -> Option<String> {
    let left = area.x - screen.x;
    let top = area.y - screen.y;
    let right = screen.w - left - area.w;
    let bottom = screen.h - top - area.h;
    if [left, top, right, bottom].iter().any(|v| *v < 0) {
        return None;
    }
    Some(format!(
        "hmonitor={id}:crop_left={left}:crop_top={top}:crop_right={right}:crop_bottom={bottom}"
    ))
}

fn capture(target: Target, gpu: bool, rate: FrameRate, quality: Quality) -> Outcome<Command> {
    let fps = rate.fps().to_string();
    let rect = target.bounds()?;
    let (width, height) = quality.dimensions(rect);
    let mut cmd = encoder()?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::null());
    let graphics = match target {
        Target::Window { handle, .. } => Some(format!("hwnd={handle}:capture_border=1")),
        Target::Monitor(id) => Some(format!("hmonitor={id}")),
        Target::Region(area) if gpu => monitors().into_iter().find_map(|(target, _)| {
            let Target::Monitor(id) = target else {
                return None;
            };
            crop_source(area, id, target.bounds().ok()?)
        }),
        _ => None,
    };
    if let Some(src) = graphics {
        let conversion = if gpu {
            ""
        } else {
            ",hwdownload,format=bgra,format=yuv420p"
        };
        let (w, h) = if quality == Quality::Light {
            (width, height)
        } else {
            (-2, -2)
        };
        let filter=format!("gfxcapture={src}:dup_frames=1:max_framerate={fps}:width={w}:height={h}:resize_mode=scale_aspect{conversion}");
        cmd.args(["-filter_complex", &filter]);
    } else {
        let filter = if quality == Quality::Light {
            format!("scale={width}:{height}:flags=fast_bilinear,setsar=1,format=yuv420p")
        } else {
            "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p".into()
        };
        cmd.args([
            "-f",
            "gdigrab",
            "-probesize",
            "32",
            "-framerate",
            &fps,
            "-offset_x",
            &rect.x.to_string(),
            "-offset_y",
            &rect.y.to_string(),
            "-video_size",
            &format!("{}x{}", rect.w, rect.h),
            "-i",
            "desktop",
            "-vf",
            &filter,
        ]);
    }
    cmd.args(["-r", &fps, "-fps_mode", "cfr"]);
    if gpu {
        let codec = if width > 4096 || height > 4096 {
            "hevc_nvenc"
        } else {
            "h264_nvenc"
        };
        cmd.args(["-c:v", codec, "-bf", "0"]);
        if quality == Quality::High {
            cmd.args([
                "-preset", "p4", "-tune", "hq", "-rc", "constqp", "-qp", "16",
            ]);
        } else {
            let (preset, cq) = if quality == Quality::Light {
                ("p1", "23")
            } else {
                ("p2", "22")
            };
            cmd.args([
                "-preset",
                preset,
                "-tune",
                "ll",
                "-rc",
                "vbr",
                "-cq",
                cq,
                "-rc-lookahead",
                "0",
                "-multipass",
                "disabled",
            ]);
        }
        if codec == "hevc_nvenc" {
            cmd.args(["-tag:v", "hvc1"]);
        }
    } else {
        cmd.args(["-c:v", "libx264", "-preset", "ultrafast"]);
        if quality == Quality::High {
            cmd.args(["-crf", "16"]);
        }
    }
    if let Some(bps) = quality.bitrate(rect, rate) {
        cmd.args([
            "-b:v",
            &bps.to_string(),
            "-maxrate",
            &(bps * 3 / 2).to_string(),
            "-bufsize",
            &(bps * 2).to_string(),
        ]);
    }
    cmd.args([
        "-an",
        "-movflags",
        "+frag_keyframe+empty_moov+default_base_moof",
        "-g",
        &(rate.fps() * 2).to_string(),
    ]);
    Ok(cmd)
}

struct Session {
    child: Child,
    log: PathBuf,
}
impl Session {
    fn start(
        target: Target,
        path: &Path,
        gpu: bool,
        rate: FrameRate,
        quality: Quality,
    ) -> Outcome<Self> {
        let log = path.with_extension("log");
        let child = capture(target, gpu, rate, quality)?
            .arg(path)
            .stderr(File::create(&log).map_err(io)?)
            .spawn()
            .map_err(io)?;
        Ok(Self { child, log })
    }
    fn error(&self) -> String {
        match fs::read_to_string(&self.log) {
            Ok(text) if text.contains("dup_frames") || text.contains("No such filter") => "Update FFmpeg to a version with gfxcapture and dup_frames. See the Glimt setup guide.".into(),
            Ok(text) if !text.is_empty() => text.chars().take(500).collect(),
            _ => "No video received. Check the selected source and FFmpeg.".into(),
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
                    "Video source unresponsive. Check the FFmpeg version and retry.".into(),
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
                eprintln!("Could not stop FFmpeg: {e}");
            }
            if let Err(e) = self.child.wait() {
                eprintln!("Could not wait for FFmpeg: {e}");
            }
        }
        if let Err(e) = fs::remove_file(&self.log) {
            eprintln!("Log: {e}");
        }
    }
}

struct TempAudio(Vec<PathBuf>);
impl Drop for TempAudio {
    fn drop(&mut self) {
        for path in &self.0 {
            if let Err(e) = fs::remove_file(path) {
                eprintln!("Audio file: {e}");
            }
        }
    }
}

pub fn record(
    target: Target,
    sound: Sound,
    rate: FrameRate,
    quality: Quality,
    output: &Path,
    stop: &AtomicBool,
    started: impl FnOnce(),
) -> Outcome<()> {
    command("ffprobe.exe")?;
    let _com = Apartment::init()?;
    let temp = output.with_extension("video.mp4");
    if output.exists() || temp.exists() {
        return Err("File name already in use.".into());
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
    let mut process = Session::start(target, &temp, true, rate, quality)?;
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
                process = Session::start(target, &temp, false, rate, quality)?;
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
    combine(&temp, &files.0, trim, clip.duration, output)
        .map_err(|e| format!("{e}\nVideo without audio saved to {}", temp.display()))?;
    fs::remove_file(temp).map_err(io)
}

fn combine(
    temp: &Path,
    tracks: &[PathBuf],
    trim: f64,
    duration: f64,
    output: &Path,
) -> Outcome<()> {
    let mut cmd = encoder()?;
    cmd.arg("-i").arg(temp);
    inputs(&mut cmd, tracks, trim);
    cmd.args(["-map", "0:v:0", "-c:v", "copy"]);
    mix(&mut cmd, tracks.len(), duration);
    run(cmd.arg(output)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_4k_capture_limits_writes_and_encoder_work() {
        let target = Target::Region(Area {
            x: 0,
            y: 0,
            w: 3840,
            h: 2160,
        });
        let cmd = capture(target, true, FrameRate::Fps60, Quality::default()).unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        for (flag, value) in [
            ("-rc", "vbr"),
            ("-b:v", "20000000"),
            ("-maxrate", "30000000"),
            ("-preset", "p2"),
            ("-multipass", "disabled"),
            ("-rc-lookahead", "0"),
        ] {
            assert_eq!(
                args[args.iter().position(|v| *v == flag).unwrap() + 1],
                value
            );
        }
    }
    #[test]
    fn original_uses_high_quality_capture() {
        let cmd = capture(Target::Desktop, true, FrameRate::Fps60, Quality::High).unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        for (flag, value) in [
            ("-rc", "constqp"),
            ("-qp", "16"),
            ("-tune", "hq"),
            ("-preset", "p4"),
        ] {
            assert_eq!(
                args[args.iter().position(|v| *v == flag).unwrap() + 1],
                value
            );
        }
    }
    #[test]
    fn crop_coordinates_are_local_and_must_fit_one_display() {
        let display = Area {
            x: -3840,
            y: 6,
            w: 3840,
            h: 2160,
        };
        let area = Area {
            x: -3800,
            y: 46,
            w: 3654,
            h: 2016,
        };
        assert_eq!(
            crop_source(area, 7, display).unwrap(),
            "hmonitor=7:crop_left=40:crop_top=40:crop_right=146:crop_bottom=104"
        );
        assert!(crop_source(Area { x: -400, ..area }, 7, display).is_none());
    }
    #[test]
    fn default_capture_requests_sixty_fps() {
        for gpu in [true, false] {
            let cmd = capture(
                Target::Region(crate::screen::Area {
                    x: 0,
                    y: 0,
                    w: 640,
                    h: 360,
                }),
                gpu,
                FrameRate::default(),
                Quality::default(),
            )
            .unwrap();
            let args: Vec<_> = cmd.get_args().collect();
            for flag in ["-framerate", "-r"] {
                if flag == "-framerate" && args.contains(&std::ffi::OsStr::new("-filter_complex")) {
                    assert!(args
                        .iter()
                        .any(|v| v.to_string_lossy().contains("max_framerate=60:")));
                    continue;
                }
                assert_eq!(
                    args[args.iter().position(|v| *v == flag).unwrap() + 1],
                    "60"
                );
            }
        }
    }
    #[test]
    fn original_video_with_one_or_two_audio_inputs() {
        let dir = PathBuf::from("target").join(format!("mux-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("video.mp4");
        run(encoder()
            .unwrap()
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x180:d=1",
                "-c:v",
                "libx264",
            ])
            .arg(&source))
        .unwrap();
        let paths = [dir.join("mic.pcm"), dir.join("system.pcm")];
        for file in &paths {
            fs::write(file, vec![0u8; 192_000]).unwrap();
        }
        for count in [1, 2] {
            let file = dir.join(format!("with-{count}.mp4"));
            combine(&source, &paths[..count], 0., 1., &file).unwrap();
            let clip = probe(&file).unwrap();
            assert!(clip.h264 && clip.sound && (clip.duration - 1.).abs() < 0.05);
        }
        fs::remove_dir_all(dir).unwrap();
    }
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
        inputs(&mut cmd, &paths, 0.);
        mix(&mut cmd, paths.len(), 1.);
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
