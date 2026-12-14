//! Finds the video encoders this PC can use and turns a quality choice into encoder settings.
//!
//! Recordings use constant-quality rate control: static desktop content costs almost nothing and
//! fast motion still gets the bits it needs, so files stay small without visible blocking.
use crate::{
    media::{command, io, Outcome},
    quality::Quality,
};
use std::{
    fs,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    Av1,
    Hevc,
    H264,
}
impl Codec {
    pub const ALL: [Self; 3] = [Self::Av1, Self::Hevc, Self::H264];
    pub fn label(self) -> &'static str {
        match self {
            Self::Av1 => "AV1",
            Self::Hevc => "HEVC",
            Self::H264 => "H.264",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Av1 => "av1",
            Self::Hevc => "hevc",
            Self::H264 => "h264",
        }
    }
    /// Largest frame side the hardware encoders accept for this codec.
    pub fn max_side(self) -> i32 {
        match self {
            Self::H264 => 4096,
            _ => 8192,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Cpu,
}
impl Vendor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Cpu => "CPU",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Nvidia => "nvidia",
            Self::Amd => "amd",
            Self::Intel => "intel",
            Self::Cpu => "cpu",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Encoder {
    pub codec: Codec,
    pub vendor: Vendor,
    /// B-frames and 10-bit coding. Older GPUs reject them, so detection records support.
    pub advanced: bool,
}

/// The CPU H.264 encoder that every FFmpeg build includes.
pub const SOFTWARE: Encoder = Encoder {
    codec: Codec::H264,
    vendor: Vendor::Cpu,
    advanced: true,
};

impl Encoder {
    pub fn name(self) -> &'static str {
        use {Codec::*, Vendor::*};
        match (self.codec, self.vendor) {
            (Av1, Nvidia) => "av1_nvenc",
            (Hevc, Nvidia) => "hevc_nvenc",
            (H264, Nvidia) => "h264_nvenc",
            (Av1, Amd) => "av1_amf",
            (Hevc, Amd) => "hevc_amf",
            (H264, Amd) => "h264_amf",
            (Av1, Intel) => "av1_qsv",
            (Hevc, Intel) => "hevc_qsv",
            (H264, Intel) => "h264_qsv",
            (Av1, Cpu) => "libsvtav1",
            (Hevc, Cpu) => "libx265",
            (H264, Cpu) => "libx264",
        }
    }
    pub fn label(self) -> String {
        format!("{} · {}", self.codec.label(), self.vendor.label())
    }
    pub fn hardware(self) -> bool {
        self.vendor != Vendor::Cpu
    }
    /// NVENC and AMF read captured GPU textures directly, without a copy through system memory.
    pub fn takes_gpu_frames(self) -> bool {
        matches!(self.vendor, Vendor::Nvidia | Vendor::Amd)
    }

    /// Encoder arguments for a recording or export.
    ///
    /// `pixel_rate` is width × height × fps and picks a preset the encoder can sustain live.
    /// `rgb_input` means the encoder converts BGRA itself (GPU path), which NVENC does with BT.601.
    pub fn args(
        self,
        quality: Quality,
        pixel_rate: u64,
        live: bool,
        rgb_input: bool,
    ) -> Vec<String> {
        let level = quality as usize;
        let mut a: Vec<String> = vec!["-c:v".into(), self.name().into()];
        let mut push = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
        match self.vendor {
            Vendor::Nvidia => {
                let cq = match self.codec {
                    Codec::H264 => [27, 23, 19],
                    Codec::Hevc => [30, 26, 22],
                    Codec::Av1 => [42, 35, 28],
                }[level];
                let preset = if !live {
                    "p7"
                } else if pixel_rate <= 140_000_000 {
                    "p6"
                } else if pixel_rate <= 280_000_000 {
                    "p5"
                } else if pixel_rate <= 560_000_000 {
                    "p4"
                } else {
                    "p3"
                };
                push(&["-preset", preset, "-tune", "hq", "-rc", "vbr", "-cq"]);
                push(&[&cq.to_string(), "-b:v", "0", "-spatial-aq", "1"]);
                push(&["-rc-lookahead", if live { "8" } else { "32" }]);
                if self.advanced {
                    push(&["-bf", "3", "-b_ref_mode", "middle"]);
                    if self.codec != Codec::H264 {
                        push(&["-highbitdepth", "1"]);
                    }
                } else {
                    push(&["-bf", "0"]);
                }
            }
            Vendor::Amd => {
                // AMF AV1 quantizers run 0–255, the others 0–51.
                let qp = match self.codec {
                    Codec::Av1 => [150, 120, 90],
                    Codec::Hevc => [28, 24, 20],
                    Codec::H264 => [26, 22, 18],
                }[level]
                    .to_string();
                push(&["-usage", "transcoding", "-quality", "quality", "-rc", "cqp"]);
                push(&["-qp_i", &qp, "-qp_p", &qp]);
                if self.codec == Codec::H264 {
                    push(&["-qp_b", &qp]);
                }
            }
            Vendor::Intel => {
                let q = match self.codec {
                    Codec::H264 => [27, 23, 19],
                    _ => [30, 26, 22],
                }[level]
                    .to_string();
                push(&["-preset", if live { "faster" } else { "slow" }]);
                push(&["-global_quality", &q]);
                if self.advanced {
                    push(&["-bf", "3"]);
                }
            }
            Vendor::Cpu => {
                let speed = if !live {
                    "slow"
                } else if pixel_rate <= 140_000_000 {
                    "veryfast"
                } else if pixel_rate <= 280_000_000 {
                    "superfast"
                } else {
                    "ultrafast"
                };
                match self.codec {
                    Codec::Av1 => {
                        let crf = [40, 34, 28][level].to_string();
                        push(&["-preset", if live { "10" } else { "6" }, "-crf", &crf]);
                    }
                    _ => {
                        let crf = [26, 22, 18][level].to_string();
                        push(&["-preset", speed, "-crf", &crf]);
                    }
                }
            }
        }
        if self.codec == Codec::Hevc {
            push(&["-tag:v", "hvc1"]);
        }
        // Tag colors so players decode exactly what was encoded. With GPU textures the encoder
        // converts RGB itself and writes its own matrix and range. Requesting them here would make
        // FFmpeg insert a software conversion that cannot read GPU frames.
        push(&["-color_primaries", "bt709", "-color_trc", "bt709"]);
        if !rgb_input {
            push(&["-colorspace", "bt709", "-color_range", "tv"]);
        }
        a
    }
}

impl Encoder {
    /// Arguments for a size-limited export that must land near an average bitrate.
    pub fn bitrate_args(self, video: u32) -> Vec<String> {
        let mut a: Vec<String> = vec!["-c:v".into(), self.name().into()];
        let mut push = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
        match self.vendor {
            Vendor::Nvidia => {
                push(&[
                    "-preset",
                    "p7",
                    "-tune",
                    "hq",
                    "-multipass",
                    "fullres",
                    "-rc",
                    "vbr",
                ]);
                push(&["-rc-lookahead", "32", "-spatial-aq", "1"]);
                push(&["-bf", if self.advanced { "3" } else { "0" }]);
            }
            Vendor::Amd => push(&[
                "-usage",
                "transcoding",
                "-quality",
                "quality",
                "-rc",
                "vbr_peak",
            ]),
            Vendor::Intel => push(&["-preset", "slow"]),
            Vendor::Cpu => push(&["-preset", "slow"]),
        }
        let peak = (u64::from(video) * 3 / 2).to_string();
        let buffer = (u64::from(video) * 2).to_string();
        push(&[
            "-b:v",
            &video.to_string(),
            "-maxrate",
            &peak,
            "-bufsize",
            &buffer,
        ]);
        if self.codec == Codec::Hevc {
            push(&["-tag:v", "hvc1"]);
        }
        push(&["-colorspace", "bt709", "-color_primaries", "bt709"]);
        push(&["-color_trc", "bt709", "-color_range", "tv"]);
        a
    }
}

/// Software pixel conversion used whenever frames pass through system memory.
pub fn cpu_convert(encoder: Encoder) -> &'static str {
    if encoder.vendor == Vendor::Cpu {
        "scale=out_color_matrix=bt709:out_range=tv:flags=bicubic,format=yuv420p"
    } else {
        "scale=out_color_matrix=bt709:out_range=tv:flags=bicubic,format=nv12"
    }
}

const CANDIDATES: [(Codec, Vendor); 9] = [
    (Codec::Av1, Vendor::Nvidia),
    (Codec::Hevc, Vendor::Nvidia),
    (Codec::H264, Vendor::Nvidia),
    (Codec::Av1, Vendor::Amd),
    (Codec::Hevc, Vendor::Amd),
    (Codec::H264, Vendor::Amd),
    (Codec::Av1, Vendor::Intel),
    (Codec::Hevc, Vendor::Intel),
    (Codec::H264, Vendor::Intel),
];

fn works(encoder: Encoder) -> bool {
    let Ok(mut cmd) = command("ffmpeg.exe") else {
        return false;
    };
    cmd.args([
        "-f",
        "lavfi",
        "-i",
        "color=c=gray:s=1280x720:r=30,format=bgra",
        "-frames:v",
        "8",
    ]);
    cmd.args(encoder.args(Quality::Balanced, 1280 * 720 * 30, true, true));
    cmd.args(["-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn cache_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(appdata).join("Glimt").join("encoders.txt"))
}

/// Identifies the FFmpeg build and graphics driver so a cached result is reused only while both stay the same.
fn fingerprint() -> String {
    let ffmpeg = command("ffmpeg.exe")
        .ok()
        .map(|c| c.get_program().to_owned())
        .and_then(|p| fs::metadata(p).ok())
        .map(|m| format!("{}:{:?}", m.len(), m.modified().ok()))
        .unwrap_or_default();
    let driver = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .map(|root| {
            ["nvEncodeAPI64.dll", "amfrt64.dll", "libvpl.dll"]
                .iter()
                .map(|dll| {
                    fs::metadata(root.join("System32").join(dll))
                        .map(|m| format!("{}:{:?}", m.len(), m.modified().ok()))
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .unwrap_or_default();
    format!("v3|{ffmpeg}|{driver}")
}

fn parse(text: &str, fingerprint: &str) -> Option<Vec<Encoder>> {
    let mut lines = text.lines();
    if lines.next()? != fingerprint {
        return None;
    }
    let mut found = Vec::new();
    for line in lines {
        let mut parts = line.split(' ');
        let (codec, vendor, advanced) = (parts.next()?, parts.next()?, parts.next()?);
        let codec = *Codec::ALL.iter().find(|c| c.key() == codec)?;
        let vendor = *[Vendor::Nvidia, Vendor::Amd, Vendor::Intel, Vendor::Cpu]
            .iter()
            .find(|v| v.key() == vendor)?;
        found.push(Encoder {
            codec,
            vendor,
            advanced: advanced == "1",
        });
    }
    Some(found)
}

fn save(found: &[Encoder], fingerprint: &str) -> Outcome<()> {
    let path = cache_path().ok_or("Missing LocalAppData.")?;
    let mut text = fingerprint.to_owned();
    for e in found {
        text.push_str(&format!(
            "\n{} {} {}",
            e.codec.key(),
            e.vendor.key(),
            u8::from(e.advanced)
        ));
    }
    fs::create_dir_all(path.parent().ok_or("Missing settings directory.")?).map_err(io)?;
    fs::write(path, text).map_err(io)
}

/// Hardware encoders that passed a short test encode, best first, followed by the CPU fallback.
/// The result is cached until FFmpeg or the graphics driver changes.
pub fn detect() -> Vec<Encoder> {
    let print = fingerprint();
    if let Some(cached) = cache_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| parse(&t, &print))
    {
        return cached;
    }
    let mut found = Vec::new();
    let mut failed_vendor = None;
    for (codec, vendor) in CANDIDATES {
        // A vendor whose H.264 and HEVC both fail is not present. Skip it quickly.
        if failed_vendor == Some(vendor) {
            continue;
        }
        let full = Encoder {
            codec,
            vendor,
            advanced: true,
        };
        if works(full) {
            found.push(full);
        } else if works(Encoder {
            advanced: false,
            ..full
        }) {
            found.push(Encoder {
                advanced: false,
                ..full
            });
        } else if codec == Codec::Hevc && !found.iter().any(|e| e.vendor == vendor) {
            failed_vendor = Some(vendor);
        }
    }
    found.push(SOFTWARE);
    if let Err(e) = save(&found, &print) {
        eprintln!("Encoder cache: {e}");
    }
    found
}

/// Best encoder for a codec, if this PC has one in hardware. H.264 always has the CPU fallback.
pub fn best(found: &[Encoder], codec: Codec) -> Option<Encoder> {
    found
        .iter()
        .copied()
        .find(|e| e.codec == codec && e.hardware())
        .or_else(|| (codec == Codec::H264).then_some(SOFTWARE))
}

/// The codec that gives the smallest files on this PC.
pub fn preferred(found: &[Encoder]) -> Codec {
    Codec::ALL
        .into_iter()
        .find(|c| best(found, *c).is_some_and(Encoder::hardware))
        .unwrap_or(Codec::H264)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_round_trips_and_rejects_other_builds() {
        let list = vec![
            Encoder {
                codec: Codec::Hevc,
                vendor: Vendor::Nvidia,
                advanced: false,
            },
            SOFTWARE,
        ];
        let mut text = "print".to_owned();
        for e in &list {
            text.push_str(&format!(
                "\n{} {} {}",
                e.codec.key(),
                e.vendor.key(),
                u8::from(e.advanced)
            ));
        }
        assert_eq!(parse(&text, "print").unwrap(), list);
        assert!(parse(&text, "other").is_none());
    }
    #[test]
    fn prefers_the_most_efficient_hardware_codec() {
        let hevc = Encoder {
            codec: Codec::Hevc,
            vendor: Vendor::Amd,
            advanced: true,
        };
        assert_eq!(preferred(&[hevc, SOFTWARE]), Codec::Hevc);
        assert_eq!(preferred(&[SOFTWARE]), Codec::H264);
        assert_eq!(best(&[SOFTWARE], Codec::Av1), None);
        assert_eq!(best(&[SOFTWARE], Codec::H264), Some(SOFTWARE));
    }
    #[test]
    fn nvenc_uses_constant_quality_and_tags_its_rgb_matrix() {
        let e = Encoder {
            codec: Codec::Av1,
            vendor: Vendor::Nvidia,
            advanced: true,
        };
        let args = e.args(Quality::Balanced, 3840 * 2160 * 60, true, true);
        let get = |k: &str| args[args.iter().position(|a| a == k).unwrap() + 1].clone();
        assert_eq!(get("-rc"), "vbr");
        assert_eq!(get("-cq"), "35");
        assert_eq!(get("-b:v"), "0");
        assert_eq!(get("-preset"), "p4");
        assert!(!args
            .iter()
            .any(|a| a == "-colorspace" || a == "-color_range"));
        let cpu = SOFTWARE.args(Quality::Best, 1920 * 1080 * 30, true, false);
        assert!(cpu
            .windows(2)
            .any(|w| w[0] == "-colorspace" && w[1] == "bt709"));
    }
}
