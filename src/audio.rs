use crate::media::{io, Outcome};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::PathBuf,
    process::Command,
    ptr::null_mut,
};
use windows::Win32::{Media::Audio::*, System::Com::*};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

const RATE: u64 = 48_000;
const BLOCK: usize = 4;
const TICKS: u64 = 10_000_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct Sound {
    pub mic: bool,
    pub desktop: bool,
}

pub(crate) struct Apartment;
impl Apartment {
    pub fn init() -> Outcome<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|e| e.to_string())?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

pub(crate) fn clock() -> u64 {
    let (mut counter, mut freq) = (0, 0);
    unsafe {
        QueryPerformanceCounter(&mut counter);
        QueryPerformanceFrequency(&mut freq);
    }
    (counter as u128 * TICKS as u128 / freq as u128) as u64
}

fn frames(ticks: u64) -> u64 {
    ticks.saturating_mul(RATE) / TICKS
}

struct Input {
    client: IAudioClient,
    capture: IAudioCaptureClient,
}
impl Input {
    fn open(mic: bool) -> windows::core::Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device =
                devices.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: RATE as u32,
                nAvgBytesPerSec: (RATE as u32) * BLOCK as u32,
                nBlockAlign: BLOCK as u16,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                | if mic { 0 } else { AUDCLNT_STREAMFLAGS_LOOPBACK };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None)?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { client, capture })
        }
    }

    fn drain(&self, track: &mut Timeline<impl Write>) -> Outcome<()> {
        let audio_error = |e: windows::core::Error| format!("Audio device stopped responding. {e}");
        unsafe {
            while self.capture.GetNextPacketSize().map_err(audio_error)? > 0 {
                let (mut data, mut count, mut flags, mut time) = (null_mut(), 0, 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut time))
                    .map_err(audio_error)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let start =
                    if time == 0 || flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
                        clock().saturating_sub(count as u64 * TICKS / RATE)
                    } else {
                        time
                    };
                let samples = if silent || data.is_null() {
                    None
                } else {
                    // WASAPI owns this buffer until ReleaseBuffer; block alignment is fixed at initialization.
                    Some(std::slice::from_raw_parts(data, count as usize * BLOCK))
                };
                let result = track.packet(start, count as u64, samples);
                self.capture.ReleaseBuffer(count).map_err(audio_error)?;
                result.map_err(io)?;
            }
        }
        Ok(())
    }
}

struct Timeline<W: Write> {
    out: W,
    epoch: u64,
    written: u64,
}
impl<W: Write> Timeline<W> {
    fn pad(&mut self, until: u64) -> std::io::Result<()> {
        const ZERO: [u8; 8192] = [0; 8192];
        while self.written < until {
            let n = (until - self.written).min((ZERO.len() / BLOCK) as u64);
            self.out.write_all(&ZERO[..n as usize * BLOCK])?;
            self.written += n;
        }
        Ok(())
    }
    fn packet(&mut self, start: u64, count: u64, samples: Option<&[u8]>) -> std::io::Result<()> {
        let pos = frames(start.saturating_sub(self.epoch));
        // Loopback can stop producing packets during silence. Preserve the gap.
        if pos > self.written + RATE / 200 {
            self.pad(pos)?;
        }
        let skip = if self.written > pos + RATE / 200 {
            (self.written - pos).min(count)
        } else {
            0
        };
        if let Some(bytes) = samples {
            self.out.write_all(&bytes[skip as usize * BLOCK..])?;
            self.written += count - skip;
        } else {
            self.pad(self.written + count - skip)?;
        }
        Ok(())
    }
}

pub(crate) struct Track {
    input: Input,
    buffer: Timeline<BufWriter<File>>,
    path: PathBuf,
}

impl Track {
    pub fn start(mic: bool, path: PathBuf, epoch: u64) -> Outcome<Self> {
        let name = if mic { "Microphone" } else { "System audio" };
        let input = Input::open(mic).map_err(|e| {
            format!(
                "{name} could not start. Check the default device and Windows permissions.\n{e}"
            )
        })?;
        let out = BufWriter::new(File::create_new(&path).map_err(io)?);
        Ok(Self {
            input,
            buffer: Timeline {
                out,
                epoch,
                written: 0,
            },
            path,
        })
    }
    pub fn drain(&mut self) -> Outcome<()> {
        self.input.drain(&mut self.buffer)
    }
    pub fn finish(mut self, end: u64) -> Outcome<PathBuf> {
        self.drain()?;
        unsafe {
            self.input.client.Stop().map_err(|e| e.to_string())?;
        }
        self.buffer
            .pad(frames(end.saturating_sub(self.buffer.epoch)))
            .map_err(io)?;
        self.buffer.out.flush().map_err(io)?;
        Ok(self.path)
    }
}

pub(crate) fn inputs(cmd: &mut Command, tracks: &[PathBuf], trim: f64) {
    for file in tracks {
        cmd.args([
            "-f",
            "s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-ss",
            &format!("{trim:.6}"),
            "-i",
        ])
        .arg(file);
    }
}

pub(crate) fn mix(cmd: &mut Command, track_count: usize, seconds: f64) {
    if track_count == 2 {
        cmd.args([
            "-filter_complex",
            "[1:a][2:a]amix=inputs=2:normalize=0,alimiter=limit=0.95:latency=1,apad[out]",
            "-map",
            "[out]",
        ]);
    } else {
        cmd.args(["-map", "1:a", "-af", "apad"]);
    }
    cmd.args([
        "-t",
        &format!("{seconds:.6}"),
        "-c:a",
        "aac",
        "-b:a",
        "160k",
    ]);
}

/// Hardware diagnostic. Opens just the selected endpoint and discards all samples.
pub fn check_device(mic: bool) -> Outcome<()> {
    let _com = Apartment::init()?;
    let input = Input::open(mic).map_err(|e| e.to_string())?;
    let mut buffer = Timeline {
        out: std::io::sink(),
        epoch: clock(),
        written: 0,
    };
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        input.drain(&mut buffer)?;
    }
    unsafe {
        input.client.Stop().map_err(|e| e.to_string())?;
    }
    if mic && buffer.written == 0 {
        return Err("No microphone samples received.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_gaps_stay_silent_and_aligned() {
        let mut track = Timeline {
            out: Vec::new(),
            epoch: 5 * TICKS,
            written: 0,
        };
        track.packet(5 * TICKS, 2, Some(&[1; 8])).unwrap();
        track.packet(6 * TICKS, 3, Some(&[2; 12])).unwrap();
        assert_eq!(track.written, RATE + 3);
        assert!(track.out[8..192000].iter().all(|v| *v == 0));
        assert_eq!(&track.out[192000..], &[2; 12]);
    }
}
