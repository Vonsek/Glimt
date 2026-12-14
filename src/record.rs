use crate::{
    audio::{clock, inputs, mix, Apartment, Sound, Track},
    encode::{best, cpu_convert, Codec, Encoder, SOFTWARE},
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

/// One way to run a recording: an encoder, and whether captured GPU textures go to it directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub encoder: Encoder,
    pub gpu: bool,
    /// Desktop duplication through GDI. Slow, but works where Windows Graphics Capture does not.
    pub legacy: bool,
}

/// Recording routes to try in order. A route that fails to start falls through to the next one.
pub fn routes(found: &[Encoder], codec: Codec, source: Area) -> Vec<Route> {
    let large = source.w.max(source.h);
    let mut list = Vec::new();
    let mut add = |encoder: Encoder| {
        if large > encoder.codec.max_side() && encoder.hardware() {
            return;
        }
        if encoder.takes_gpu_frames() {
            list.push(Route {
                encoder,
                gpu: true,
                legacy: false,
            });
        }
        list.push(Route {
            encoder,
            gpu: false,
            legacy: false,
        });
    };
    if let Some(e) = best(found, codec) {
        add(e);
    }
    // Then any other hardware codec, most efficient first, before falling back to the CPU.
    for c in Codec::ALL {
        if c != codec {
            if let Some(e) = best(found, c).filter(|e| e.hardware()) {
                add(e);
            }
        }
    }
    list.push(Route {
        encoder: SOFTWARE,
        gpu: false,
        legacy: false,
    });
    let fallback = list
        .iter()
        .find(|r| !r.gpu && r.encoder.hardware())
        .map_or(SOFTWARE, |r| r.encoder);
    list.push(Route {
        encoder: fallback,
        gpu: false,
        legacy: true,
    });
    list
}

fn capture(target: Target, route: Route, rate: FrameRate, quality: Quality) -> Outcome<Command> {
    let fps = rate.fps().to_string();
    let rect = target.bounds()?;
    let mut cmd = encoder()?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::null());
    let graphics = match target {
        _ if route.legacy => None,
        Target::Window { handle, .. } => Some(format!("hwnd={handle}:capture_border=1")),
        Target::Monitor(id) => Some(format!("hmonitor={id}")),
        Target::Region(area) => monitors().into_iter().find_map(|(target, _)| {
            let Target::Monitor(id) = target else {
                return None;
            };
            crop_source(area, id, target.bounds().ok()?)
        }),
        _ => None,
    };
    let convert = cpu_convert(route.encoder);
    let gpu = route.gpu && graphics.is_some();
    if let Some(src) = graphics {
        let conversion = if gpu {
            String::new()
        } else {
            format!(",hwdownload,format=bgra,{convert}")
        };
        let filter = format!(
            "gfxcapture={src}:dup_frames=1:max_framerate={fps}:width=-2:height=-2:resize_mode=scale_aspect{conversion}"
        );
        cmd.args(["-filter_complex", &filter]);
    } else {
        cmd.args([
            "-f",
            "gdigrab",
            "-probesize",
            "32",
            "-framerate",
            &fps,
            "-draw_mouse",
            "1",
            "-offset_x",
            &rect.x.to_string(),
            "-offset_y",
            &rect.y.to_string(),
            "-video_size",
            &format!("{}x{}", rect.w, rect.h),
            "-i",
            "desktop",
            "-vf",
            &format!("pad=ceil(iw/2)*2:ceil(ih/2)*2,{convert}"),
        ]);
    }
    cmd.args(["-r", &fps, "-fps_mode", "cfr"]);
    let pixel_rate = rect.w as u64 * rect.h as u64 * u64::from(rate.fps());
    cmd.args(route.encoder.args(quality, pixel_rate, true, gpu));
    cmd.args([
        "-g",
        &(rate.fps() * 3).to_string(),
        "-an",
        "-movflags",
        "+frag_keyframe+empty_moov+default_base_moof",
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
        route: Route,
        rate: FrameRate,
        quality: Quality,
    ) -> Outcome<Self> {
        let log = path.with_extension("log");
        if path.exists() {
            fs::remove_file(path).map_err(io)?;
        }
        let child = capture(target, route, rate, quality)?
            .arg(path)
            .stderr(File::create(&log).map_err(io)?)
            .spawn()
            .map_err(io)?;
        Ok(Self { child, log })
    }
    fn error(&self) -> String {
        match fs::read_to_string(&self.log) {
            Ok(text) if text.contains("dup_frames") || text.contains("No such filter") => {
                "The bundled FFmpeg is missing or outdated. Reinstall Glimt.".into()
            }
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

/// Everything a recording needs besides where it goes.
#[derive(Clone, Debug)]
pub struct Plan {
    pub target: Target,
    pub sound: Sound,
    pub rate: FrameRate,
    pub quality: Quality,
    pub codec: Codec,
    pub encoders: Vec<Encoder>,
}

/// Records until `stop` is set. Returns the encoder that produced the file.
pub fn record(
    plan: &Plan,
    output: &Path,
    stop: &AtomicBool,
    started: impl FnOnce(),
) -> Outcome<Encoder> {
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
        (plan.sound.desktop, false, "system.pcm"),
        (plan.sound.mic, true, "mic.pcm"),
    ] {
        if enabled {
            let path = output.with_extension(ext);
            tracks.push(Track::start(mic, path.clone(), epoch)?);
            files.0.push(path);
        }
    }
    let ladder = routes(&plan.encoders, plan.codec, plan.target.bounds()?);
    let mut step = 0;
    let mut process = Session::start(plan.target, &temp, ladder[0], plan.rate, plan.quality)?;
    let mut notify = Some(started);
    let mut launch = Instant::now();
    let mut errors = Vec::new();
    loop {
        for track in &mut tracks {
            track.drain()?;
        }
        if let Some(status) = process.child.try_wait().map_err(io)? {
            let early = launch.elapsed() < Duration::from_secs(4);
            if !status.success()
                && early
                && step + 1 < ladder.len()
                && !stop.load(Ordering::Acquire)
            {
                errors.push(process.error());
                drop(process);
                step += 1;
                process =
                    Session::start(plan.target, &temp, ladder[step], plan.rate, plan.quality)?;
                launch = Instant::now();
                continue;
            }
            if !status.success() {
                errors.push(process.error());
                return Err(errors.pop().unwrap_or_default());
            }
            break;
        }
        if launch.elapsed() >= Duration::from_millis(600) {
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
    let used = ladder[step].encoder;
    let clip = probe(&temp)?;
    let elapsed = (end - epoch) as f64 / 10_000_000.;
    let trim = (elapsed - clip.duration).max(0.);
    combine(&temp, &files.0, trim, clip.duration, output, used.codec)
        .map_err(|e| format!("{e}\nVideo saved to {}", temp.display()))?;
    fs::remove_file(temp).map_err(io)?;
    Ok(used)
}

/// Writes the final MP4: the video stream copied as is, audio mixed to AAC, index at the front
/// so the file opens and seeks instantly everywhere.
fn combine(
    temp: &Path,
    tracks: &[PathBuf],
    trim: f64,
    duration: f64,
    output: &Path,
    codec: Codec,
) -> Outcome<()> {
    let mut cmd = encoder()?;
    cmd.arg("-i").arg(temp);
    inputs(&mut cmd, tracks, trim);
    cmd.args(["-map", "0:v:0", "-c:v", "copy"]);
    if codec == Codec::Hevc {
        cmd.args(["-tag:v", "hvc1"]);
    }
    if !tracks.is_empty() {
        mix(&mut cmd, tracks.len(), duration);
    }
    cmd.args(["-movflags", "+faststart"]);
    run(cmd.arg(output)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn nvidia(codec: Codec) -> Encoder {
        Encoder {
            codec,
            vendor: crate::encode::Vendor::Nvidia,
            advanced: true,
        }
    }
    fn uhd() -> Area {
        Area {
            x: 0,
            y: 0,
            w: 3840,
            h: 2160,
        }
    }
    #[test]
    fn routes_prefer_gpu_frames_then_fall_back_to_cpu() {
        let found = [nvidia(Codec::Av1), nvidia(Codec::H264), SOFTWARE];
        let list = routes(&found, Codec::Av1, uhd());
        assert!(list[0].gpu && list[0].encoder == nvidia(Codec::Av1));
        assert!(!list[1].gpu && list[1].encoder == nvidia(Codec::Av1));
        assert_eq!(list[2].encoder, nvidia(Codec::H264));
        assert_eq!(list[list.len() - 2].encoder, SOFTWARE);
        let last = list.last().unwrap();
        assert!(last.legacy && last.encoder == nvidia(Codec::Av1));
        let wide = Area { w: 7680, ..uhd() };
        assert!(routes(&found, Codec::H264, wide)
            .iter()
            .all(|r| r.encoder.codec != Codec::H264 || !r.encoder.hardware()));
    }
    #[test]
    fn gpu_capture_feeds_the_encoder_directly_with_constant_quality() {
        let route = Route {
            encoder: nvidia(Codec::Hevc),
            gpu: true,
            legacy: false,
        };
        let cmd = capture(
            Target::Region(uhd()),
            route,
            FrameRate::Fps60,
            Quality::default(),
        )
        .unwrap();
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let get = |k: &str| args[args.iter().position(|v| v == k).unwrap() + 1].clone();
        assert_eq!(get("-c:v"), "hevc_nvenc");
        assert_eq!(get("-rc"), "vbr");
        assert_eq!(get("-b:v"), "0");
        assert_eq!(get("-g"), "180");
        assert!(!args.iter().any(|a| a.contains("hwdownload")));
    }
    #[test]
    fn cpu_route_converts_with_bt709() {
        let cmd = capture(
            Target::Desktop,
            Route {
                encoder: SOFTWARE,
                gpu: false,
                legacy: false,
            },
            FrameRate::Fps30,
            Quality::Best,
        )
        .unwrap();
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.iter().any(|a| a.contains("out_color_matrix=bt709")));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "-colorspace" && w[1] == "bt709"));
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
            combine(&source, &paths[..count], 0., 1., &file, Codec::H264).unwrap();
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
