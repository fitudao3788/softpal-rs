//! What the player starts with.
use super::*;

#[derive(Default)]
pub(super) struct Options {
    /// Its folder and the one for its saves. Without a game there is a list of them.
    pub(super) game: Option<(PathBuf, PathBuf)>,
    /// The list of games, on systems that start with it.
    pub(super) library: Option<PathBuf>,
    pub(super) fullscreen: bool,
    pub(super) exit_after: Option<u64>,
    pub(super) behind: bool,
    pub(super) debug: bool,
    pub(super) gpu: Option<Choice>,
    pub(super) scaler: Option<Scaler>,
    pub(super) rate: Option<Rate>,
    pub(super) sync: Option<bool>,
    pub(super) todo: Vec<(u64, String)>,
}

impl Options {
    /// For this run; it is remembered once something is changed in the settings.
    pub(super) fn adjust(&self, settings: &mut Settings) {
        if let Some(c) = &self.gpu {
            settings.choice = c.clone()
        }
        if let Some(scaler) = self.scaler {
            settings.scaler = scaler
        }
        if let Some(r) = self.rate {
            settings.rate = r
        }
        if let Some(s) = self.sync {
            settings.sync = s
        }
    }
}
