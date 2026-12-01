pub mod chrome;
pub mod recent;
pub mod richclip;
pub mod synced;

/// Only fixed error categories cross from the child process into Cue.
/// Child output can contain tab titles, URLs, and clipboard contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotConnected,
    PermissionDenied,
    TimedOut,
    Unavailable,
    StaleTarget,
    InvalidCommand,
    TooLarge,
    InvalidResponse,
}

impl Error {
    pub fn message(self) -> &'static str {
        match self {
            Self::NotConnected => "No Chrome profile is connected.",
            Self::PermissionDenied => "Chrome denied access for this profile.",
            Self::TimedOut => "The provider did not answer in time.",
            Self::Unavailable => "The provider is unavailable.",
            Self::StaleTarget => "The selected item is no longer available.",
            Self::InvalidCommand => "The installed provider does not support this command.",
            Self::TooLarge | Self::InvalidResponse => "The provider returned an invalid response.",
        }
    }
}
