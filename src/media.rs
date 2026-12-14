use crate::plan::SizeLimit;
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type Outcome<T> = Result<T, String>;

pub fn io(e: std::io::Error) -> String {
    e.to_string()
}

pub fn command(name: &str) -> Outcome<Command> {
    let beside = std::env::current_exe().map_err(io)?.with_file_name(name);
    let runtime = beside.with_file_name("media").join(name);
    let path = if beside.is_file() {
        beside
    } else if runtime.is_file() {
        runtime
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .find(|file| file.is_file())
            .ok_or_else(|| {
                format!("{name} is missing. Place FFmpeg and FFprobe next to Glimt or in PATH.")
            })?
    };
    let mut cmd = Command::new(path);
    cmd.creation_flags(0x08000000).stdin(Stdio::null()).args([
        "-hide_banner",
        "-loglevel",
        "error",
    ]);
    Ok(cmd)
}

pub fn encoder() -> Outcome<Command> {
    let mut cmd = command("ffmpeg.exe")?;
    cmd.arg("-y");
    Ok(cmd)
}

pub fn run(cmd: &mut Command) -> Outcome<String> {
    let out = cmd.output().map_err(io)?;
    if !out.status.success() {
        let detail: String = String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(500)
            .collect();
        return Err(format!("Media error ({})\n{}", out.status, detail));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[derive(Debug)]
pub struct Clip {
    pub fps: f64,
    pub duration: f64,
    pub sound: bool,
    pub h264: bool,
}

pub fn probe(file: &Path) -> Outcome<Clip> {
    let out = run(command("ffprobe.exe")?
        .args([
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,avg_frame_rate",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(file))?;
    let duration = out
        .lines()
        .find_map(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.)
        .ok_or("Could not read the video duration.")?;
    if !out.lines().any(|s| s == "video") {
        return Err("No video stream.".into());
    }
    Ok(Clip {
        fps: out
            .lines()
            .find_map(|s| {
                let (n, d) = s.split_once('/')?;
                let rate = n.parse::<f64>().ok()? / d.parse::<f64>().ok()?;
                (rate.is_finite() && rate > 0.).then_some(rate)
            })
            .ok_or("Could not read the video frame rate.")?,
        duration,
        sound: out.lines().any(|s| s == "audio"),
        h264: out.lines().any(|s| s == "h264"),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Discord,
    Av1,
    Gif,
}

pub fn export(input: &Path, mode: Preset) -> Outcome<PathBuf> {
    export_with_limit(input, mode, SizeLimit::default())
}
pub fn export_with_limit(input: &Path, mode: Preset, limit: SizeLimit) -> Outcome<PathBuf> {
    let clip = probe(input)?;
    if mode == Preset::Discord
        && clip.h264
        && fs::metadata(input).map_err(io)?.len() <= limit.bytes()
    {
        return Ok(input.to_owned());
    }
    let ext = match mode {
        Preset::Gif => "gif".to_owned(),
        Preset::Discord => format!("{}MB.mp4", limit.mb()),
        Preset::Av1 => format!("AV1.{}MB.mp4", limit.mb()),
    };
    let dest = input.with_extension(&ext);
    if dest.exists() {
        return Err(format!("File already exists.\n{}", dest.display()));
    }
    let tmp = input.with_extension(format!("part.{ext}"));
    if tmp.exists() {
        return Err(format!(
            "Export in progress or interrupted.\n{}",
            tmp.display()
        ));
    }
    let result = match mode {
        Preset::Gif => make_gif(input, &tmp),
        Preset::Discord | Preset::Av1 => compress(input, &tmp, &clip, mode == Preset::Av1, limit),
    }
    .and_then(|_| fs::rename(&tmp, &dest).map_err(io));
    if result.is_err() && tmp.exists() {
        fs::remove_file(tmp).map_err(io)?;
    }
    result.map(|_| dest)
}

fn make_gif(input: &Path, tmp: &Path) -> Outcome<()> {
    // Per-frame palettes keep memory bounded even for long recordings.
    run(encoder()?.arg("-i").arg(input).args(["-an","-filter_complex",
        "[0:v]fps=12,scale=w='min(iw,800)':h='min(ih,600)':force_original_aspect_ratio=decrease:flags=bicubic,split[a][b];[a]palettegen=stats_mode=single:max_colors=192[p];[b][p]paletteuse=new=1:dither=bayer:bayer_scale=3",
        "-loop","0"]).arg(tmp))?;
    Ok(())
}

fn compress(input: &Path, tmp: &Path, source: &Clip, av1: bool, limit: SizeLimit) -> Outcome<()> {
    let mut gpu = true;
    for attempt in 0..3 {
        let b = limit.budget(source.duration, source.sound, attempt)?;
        let fps = source.fps.min(f64::from(b.fps));
        let vf=format!("fps={fps},scale=w='min(iw,{})':h='min(ih,{})':force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos,setsar=1,format=yuv420p",b.width,b.height);
        let encode = |gpu: bool| -> Outcome<()> {
            let mut cmd = encoder()?;
            cmd.arg("-i").arg(input).args(["-map", "0:v:0", "-vf", &vf]);
            if gpu {
                cmd.args([
                    "-c:v",
                    if av1 { "av1_nvenc" } else { "h264_nvenc" },
                    "-preset",
                    "p7",
                    "-tune",
                    "hq",
                    "-multipass",
                    "fullres",
                    "-rc",
                    "vbr",
                    "-rc-lookahead",
                    "32",
                    "-bf",
                    "3",
                    "-temporal-aq",
                    "1",
                ]);
            } else if av1 {
                cmd.args([
                    "-c:v",
                    "libaom-av1",
                    "-cpu-used",
                    "7",
                    "-row-mt",
                    "1",
                    "-threads",
                    "8",
                ]);
            } else {
                cmd.args(["-c:v", "libx264", "-preset", "medium"]);
            }
            cmd.args([
                "-b:v",
                &b.video.to_string(),
                "-maxrate",
                &(b.video * 2).to_string(),
                "-bufsize",
                &(b.video * 2).to_string(),
            ]);
            if b.audio > 0 {
                cmd.args([
                    "-map",
                    "0:a:0",
                    "-c:a",
                    "aac",
                    "-b:a",
                    &b.audio.to_string(),
                    "-ac",
                    if b.audio < 64000 { "1" } else { "2" },
                ]);
            }
            run(cmd.args(["-movflags", "+faststart"]).arg(tmp))?;
            Ok(())
        };
        if let Err(first) = encode(gpu) {
            if !gpu {
                return Err(first);
            }
            gpu = false;
            encode(false).map_err(|e| format!("{first}\n{e}"))?;
        }
        let bytes = fs::metadata(tmp).map_err(io)?.len();
        if bytes <= limit.bytes() {
            let out = probe(tmp)?;
            if out.sound != source.sound || (source.duration - out.duration).abs() > 0.25 {
                return Err("Exported audio or duration differs from the original.".into());
            }
            return Ok(());
        }
    }
    Err(format!(
        "Unable to reach {} MB. Your original is safe.",
        limit.mb()
    ))
}
