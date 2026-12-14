pub const LIMIT: u64 = 19_000_000;

#[derive(Debug)]
pub struct Budget {
    pub video: u32,
    pub audio: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

pub fn budget(seconds: f64, audio: bool, attempt: u32) -> Result<Budget, String> {
    if !seconds.is_finite() || seconds <= 0. {
        return Err("Could not read video duration.".into());
    }
    // Reserve room for MP4 metadata, packet overhead and rate control drift.
    let total = ((LIMIT as f64 * 8.0 * 0.94) / seconds).min(24_000_000.) as u32;
    let audio = if !audio {
        0
    } else if total >= 600_000 {
        96_000
    } else if total >= 240_000 {
        64_000
    } else {
        32_000
    };
    let video = (total.saturating_sub(audio) as f64 * 0.78_f64.powf(attempt as f64)) as u32;
    if video < 64_000 {
        return Err(
            "This clip is too long for a usable 19 MB video. Your original is safe.".into(),
        );
    }
    let (width, height, fps) = match video {
        10_000_000.. => (1920, 1080, 60),
        3_900_000.. => (1920, 1080, 30),
        1_150_000.. => (1280, 720, 30),
        650_000.. => (960, 540, 24),
        320_000.. => (768, 432, 20),
        160_000.. => (640, 360, 15),
        _ => (426, 240, 12),
    };
    Ok(Budget {
        video,
        audio,
        width,
        height,
        fps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn share_gameplay_at_thirty_fps_and_retain_sixty_for_short_clips() {
        let long = budget(106.88, true, 0).unwrap();
        assert_eq!((long.width, long.height, long.fps), (1280, 720, 30));
        assert_eq!(budget(12., true, 0).unwrap().fps, 60);
    }
    #[test]
    fn size_cap_includes_audio_and_container() {
        for seconds in [1., 15., 90., 300., 900.] {
            for sound in [true, false] {
                let b = budget(seconds, sound, 0).unwrap();
                assert!(((b.video + b.audio) as f64) * seconds / 8. < 19_000_000.0 * 0.97);
                assert_eq!(b.audio > 0, sound);
                let retry = budget(seconds, sound, 1).unwrap();
                assert!(retry.video < b.video);
                assert!(b.width >= retry.width);
            }
        }
        assert!(budget(120., true, 0).unwrap().video < budget(120., false, 0).unwrap().video);
    }
    #[test]
    fn refuses_bad_durations_and_unusable_bitrates() {
        for invalid in [0., -1., f64::NAN, f64::INFINITY, 86400.] {
            assert!(budget(invalid, true, 0).is_err());
        }
    }
}
