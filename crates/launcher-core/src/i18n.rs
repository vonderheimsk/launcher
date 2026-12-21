//! Compile-time locale selection shared by the UI and headless workflows.
mod en;
pub use en::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_counts() {
        assert_eq!(LOCALE, "en");
        assert_eq!(project_count(0), "0 projects on this page");
        assert_eq!(project_count(1), "1 project on this page");
        assert_eq!(project_count(2), "2 projects on this page");
        assert_eq!(download_count(1), "1 download");
        assert_eq!(download_count(10), "10 downloads");
        assert_eq!(version_count("Mojang", 1), "Mojang · 1 version");
        assert_eq!(version_count(CACHED, 2), "Cached catalog · 2 versions");
        assert!(version_count(CACHED, 0).contains("No matches"));
    }

    #[test]
    fn english_messages_preserve_values() {
        assert_eq!(progress(ASSETS, 3, 12), "Assets   ·   3 of 12");
        assert_eq!(
            checking("1.14 Pre-Release 5"),
            "Checking Minecraft 1.14 Pre-Release 5…"
        );
        assert_eq!(
            crate::Instance::validated(1, "World", "a b").unwrap_err(),
            INVALID_NICKNAME
        );
    }
}
