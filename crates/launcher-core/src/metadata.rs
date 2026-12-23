pub const NAME: &str = "Launcher";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");

pub fn window_title() -> String {
    format!("{NAME} {VERSION}")
}

// Keep in sync with the pinned manifests in launcher-platform.
pub const GAME_VERSION: &str = "1.21.1";
pub const JAVA_MAJOR: u8 = 21;
pub const ASSET_INDEX: &str = "17";
pub const MAX_HEAP_MIB: u32 = 2048;

pub fn instance_label() -> String {
    crate::i18n::vanilla(GAME_VERSION)
}
