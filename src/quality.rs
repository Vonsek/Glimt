use crate::{record::FrameRate, screen::Area};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    Light,
    #[default]
    Balanced,
    High,
}

impl Quality {
    pub fn dimensions(self, source: Area) -> (i32, i32) {
        let (w, h) = (source.w, source.h);
        if self != Self::Light {
            return (w, h);
        }
        // Fit portrait and landscape captures without stretching or upscaling.
        let scale = (1920.0 / f64::from(w.max(h)))
            .min(1080.0 / f64::from(w.min(h)))
            .min(1.0);
        let even = |n: i32| ((f64::from(n) * scale / 2.).round() as i32 * 2).max(2);
        (even(w), even(h))
    }

    pub fn bitrate(self, source: Area, rate: FrameRate) -> Option<u32> {
        let (w, h) = self.dimensions(source);
        let mbps = match self {
            Self::High => return None,
            Self::Light => {
                if w * h > 1280 * 720 {
                    8
                } else {
                    4
                }
            }
            Self::Balanced => match i64::from(w) * i64::from(h) {
                ..=921_600 => 5,
                921_601..=2_073_600 => 10,
                2_073_601..=3_686_400 => 14,
                3_686_401..=8_294_400 => 20,
                _ => 32,
            },
        };
        Some(
            mbps * match rate {
                FrameRate::Fps30 => 700_000,
                FrameRate::Fps60 => 1_000_000,
                FrameRate::Fps120 => 1_500_000,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn area(w: i32, h: i32) -> Area {
        Area { x: 0, y: 0, w, h }
    }
    #[test]
    fn light_fits_wide_and_portrait_sources() {
        for (src, want) in [
            (area(3840, 2160), (1920, 1080)),
            (area(2160, 3840), (1080, 1920)),
            (area(7680, 2160), (1920, 540)),
            (area(640, 360), (640, 360)),
            (area(3654, 2016), (1920, 1060)),
        ] {
            assert_eq!(Quality::Light.dimensions(src), want);
            assert_eq!(Quality::default().dimensions(src), (src.w, src.h));
        }
    }
    #[test]
    fn budgets_follow_frames_and_pixels() {
        let uhd = area(3840, 2160);
        assert_eq!(
            Quality::Light.bitrate(uhd, FrameRate::Fps60),
            Some(8_000_000)
        );
        assert_eq!(
            Quality::Balanced.bitrate(uhd, FrameRate::Fps30),
            Some(14_000_000)
        );
        assert_eq!(
            Quality::Balanced.bitrate(uhd, FrameRate::Fps120),
            Some(30_000_000)
        );
        assert_eq!(Quality::High.bitrate(uhd, FrameRate::Fps60), None);
    }
}
