use super::{offset::Utf8Range, selection::SpikeSelection};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompositionState {
    pub original_range: Utf8Range,
    pub original_text: String,
    pub selection_before: SpikeSelection,
    pub current_range: Utf8Range,
    pub current_text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositionPhase {
    Idle,
    Marked,
    Committed,
    Cancelled,
    AmbiguousTermination,
}

impl CompositionPhase {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Marked => "Marked",
            Self::Committed => "Committed",
            Self::Cancelled => "Cancelled",
            Self::AmbiguousTermination => "AmbiguousTermination",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompositionOutcome {
    Updated,
    Cancelled,
    IgnoredNoActiveComposition,
    AmbiguousTermination,
}
