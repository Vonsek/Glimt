use crate::{
    encode::{best, Codec, Encoder, SOFTWARE},
    plan::SizeLimit,
};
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

#[derive(Debug, Default, Clone)]
pub struct Clip {
    pub fps: f64,
    pub duration: f64,
    pub sound: bool,
    pub h264: bool,
    pub codec: String,
    pub width: u32,
    pub height: u32,
}

pub fn probe(file: &Path) -> Outcome<Clip> {
    let out = run(command("ffprobe.exe")?
        .args([
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,avg_frame_rate,width,height",
            "-of",
            "compact=p=0",
        ])
        .arg(file))?;
    let mut clip = Clip::default();
    let mut video = false;
    // One line per stream, plus one for the container: key=value pairs separated by '|'.
    for line in out.lines() {
        let fields: Vec<(&str, &str)> = line.split('|').filter_map(|f| f.split_once('=')).collect();
        let get = |k: &str| fields.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
        match get("codec_type") {
            Some("video") if !video => {
                video = true;
                clip.codec = get("codec_name").unwrap_or_default().to_owned();
                clip.width = get("width").and_then(|v| v.parse().ok()).unwrap_or(0);
                clip.height = get("height").and_then(|v| v.parse().ok()).unwrap_or(0);
                if let Some((n, d)) = get("avg_frame_rate").and_then(|v| v.split_once('/')) {
                    if let (Ok(n), Ok(d)) = (n.parse::<f64>(), d.parse::<f64>()) {
                        if d > 0. && (n / d).is_finite() && n / d > 0. {
                            clip.fps = n / d;
                        }
                    }
                }
            }
            Some("audio") => clip.sound = true,
            Some(_) => {}
            None => {
                if let Some(d) = get("duration").and_then(|v| v.parse::<f64>().ok()) {
                    if d.is_finite() && d > 0. {
                        clip.duration = d;
                    }
                }
            }
        }
    }
    if !video {
        return Err("No video stream.".into());
    }
    if clip.duration <= 0. {
        return Err("Could not read the video duration.".into());
    }
    if clip.fps <= 0. {
        return Err("Could not read the video frame rate.".into());
    }
    clip.h264 = clip.codec == "h264";
    Ok(clip)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// H.264 MP4 under a size limit. Plays everywhere, including Discord previews.
    Share,
    Gif,
}

pub fn export(input: &Path, mode: Preset) -> Outcome<PathBuf> {
    export_with_limit(input, mode, SizeLimit::default(), &[SOFTWARE])
}
pub fn export_with_limit(
    input: &Path,
    mode: Preset,
    limit: SizeLimit,
    encoders: &[Encoder],
) -> Outcome<PathBuf> {
    let clip = probe(input)?;
    if mode == Preset::Share && clip.h264 && fs::metadata(input).map_err(io)?.len() <= limit.bytes()
    {
        return Ok(input.to_owned());
    }
    let ext = match mode {
        Preset::Gif => "gif".to_owned(),
        Preset::Share => format!("{}MB.mp4", limit.mb()),
    };
    let dest = input.with_extension(&ext);
    if dest.exists() {
        return Ok(dest);
    }
    let tmp = input.with_extension(format!("part.{ext}"));
    if tmp.exists() {
        fs::remove_file(&tmp).map_err(io)?;
    }
    let result = match mode {
        Preset::Gif => make_gif(input, &tmp),
        Preset::Share => compress(input, &tmp, &clip, limit, encoders),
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
        "[0:v]fps=15,scale=w='min(iw,960)':h='min(ih,720)':force_original_aspect_ratio=decrease:flags=lanczos,split[a][b];[a]palettegen=stats_mode=single:max_colors=256[p];[b][p]paletteuse=new=1:dither=sierra2_4a",
        "-loop","0"]).arg(tmp))?;
    Ok(())
}

fn compress(
    input: &Path,
    tmp: &Path,
    source: &Clip,
    limit: SizeLimit,
    encoders: &[Encoder],
) -> Outcome<()> {
    let hardware = best(encoders, Codec::H264).filter(|e| e.hardware());
    let mut choice = hardware.unwrap_or(SOFTWARE);
    for attempt in 0..3 {
        let b = limit.budget(source.duration, source.sound, attempt)?;
        let fps = source.fps.min(f64::from(b.fps));
        let vf = format!(
            "fps={fps},scale=w='min(iw,{})':h='min(ih,{})':force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos:out_color_matrix=bt709:out_range=tv,setsar=1,format=yuv420p",
            b.width, b.height
        );
        let encode = |e: Encoder| -> Outcome<()> {
            let mut cmd = encoder()?;
            cmd.arg("-i").arg(input).args(["-map", "0:v:0", "-vf", &vf]);
            cmd.args(e.bitrate_args(b.video));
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
        if let Err(first) = encode(choice) {
            if !choice.hardware() {
                return Err(first);
            }
            choice = SOFTWARE;
            encode(choice).map_err(|e| format!("{first}\n{e}"))?;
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
