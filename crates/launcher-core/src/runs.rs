//! When each instance was played, and for how long.
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Closed,
    Error(i32),
    /// The launcher ended before the game.
    Unknown,
}

/// From the start to the end of the game process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Zero until it is saved.
    pub id: i64,
    pub instance: i64,
    /// Dates in seconds since 1970, as the PC tells them.
    pub started: i64,
    /// While the game is open, and after an unknown end, the date of the last save.
    pub ended: i64,
    /// Does not follow the date. Time with the PC asleep does not count.
    pub seconds: i64,
    /// `None` while the game is open.
    pub end: Option<End>,
}

/// The runs of one instance, in the order they were recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Runs(pub Vec<Run>);

impl Runs {
    /// When the last one ended.
    pub fn last_played(&self) -> Option<i64> {
        let ended = self.0.iter().rfind(|run| run.end.is_some());
        ended.map(|run| run.ended)
    }

    pub fn total_seconds(&self) -> i64 {
        self.0.iter().map(|run| run.seconds).sum()
    }
}

/// The date of the PC, in seconds since 1970.
pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}
