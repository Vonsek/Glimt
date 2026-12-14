/// How much detail a recording keeps. All levels record at the source's full resolution and use
/// constant-quality encoding, so only motion-heavy footage grows the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    Small = 0,
    #[default]
    Balanced = 1,
    Best = 2,
}

impl Quality {
    pub const ALL: [Self; 3] = [Self::Small, Self::Balanced, Self::Best];
    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Smaller",
            Self::Balanced => "Balanced",
            Self::Best => "Best",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Balanced => "balanced",
            Self::Best => "best",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.key() == key)
    }
}
