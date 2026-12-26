pub mod accounts;
pub mod config;
pub mod i18n;
pub mod java;
pub mod jvm;
pub mod library;
use config::Configuration;
use places::Place;
pub mod catalog;
pub mod coordinator;
pub mod metadata;
pub mod places;
pub mod play;
pub mod queue;
pub mod runs;
pub mod tasks;
pub mod versions;

pub use metadata::{GAME_VERSION as GAME, VERSION};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: i64,
    pub name: String,
    /// The nickname in the game, from its account.
    pub player: String,
    /// The account it keeps. `None` follows the default.
    pub account: Option<i64>,
    /// `None` for a place that this build does not know. The library keeps it.
    pub place: Option<Place>,
    pub config: Configuration,
}

impl Instance {
    pub fn validated(id: i64, name: &str, player: &str) -> Result<Self, &'static str> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err(i18n::INVALID_NAME);
        }
        Ok(Self {
            id,
            name: name.into(),
            player: nickname(player)?,
            account: None,
            place: None,
            config: Configuration::reference(false),
        })
    }
}

pub fn nickname(text: &str) -> Result<String, &'static str> {
    let text = text.trim();
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    if !(3..=16).contains(&text.len()) || !text.bytes().all(allowed) {
        return Err(i18n::INVALID_NICKNAME);
    }
    Ok(text.into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Preparing(&'static str, usize, usize),
    Running,
    Finished,
    Canceled,
    /// Nothing started. Playing needs `Client::play_anyway` with this.
    AskJava(java::Mismatch),
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_names() {
        assert!(Instance::validated(1, "  ", "Player").is_err());
        assert!(Instance::validated(1, "Survival", "a b").is_err());
        assert_eq!(
            Instance::validated(1, " World ", " Player_1 ")
                .unwrap()
                .name,
            "World"
        );
    }
}
