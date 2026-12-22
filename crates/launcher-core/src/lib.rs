//! Domain types shared by the library and the Vanilla launcher.
pub mod config;
pub mod i18n;
use config::Configuration;
pub mod catalog;
pub mod coordinator;
pub mod metadata;
pub mod queue;
pub mod tasks;
pub mod versions;

pub use metadata::{GAME_VERSION as GAME, VERSION};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: i64,
    pub name: String,
    pub player: String,
    pub config: Configuration,
}

impl Instance {
    pub fn validated(id: i64, name: &str, player: &str) -> Result<Self, &'static str> {
        let name = name.trim();
        let player = player.trim();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err(i18n::INVALID_NAME);
        }
        if !(3..=16).contains(&player.len())
            || !player
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(i18n::INVALID_NICKNAME);
        }
        Ok(Self {
            id,
            name: name.into(),
            player: player.into(),
            config: Configuration::reference(false),
        })
    }
}

#[derive(Clone, Debug)]
pub enum Progress {
    Preparing(&'static str, usize, usize),
    Running,
    Finished,
    Canceled,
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
