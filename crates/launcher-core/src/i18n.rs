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
        assert_eq!(task_summary([0; 5]), NO_TASKS);
        assert_eq!(task_summary([0, 2, 0, 1, 0]), "2 running, 1 waiting");
        assert_eq!(
            task_summary([2, 0, 1, 1, 3]),
            "2 in game, 1 paused, 1 waiting, 3 failed"
        );
        assert_eq!(clock(98), "1:38");
        assert_eq!(clock(3600 + 65), "1:01:05");
    }

    #[test]
    fn english_play_times() {
        let hour = 3600;
        for (ago, total, expected) in [
            (-hour, 0, "Played just now  ·  less than 1 min in total"),
            (59, 60, "Played just now  ·  1 min in total"),
            (60, 59 * 60 + 59, "Played 1 minute ago  ·  59 min in total"),
            (2 * hour, hour, "Played 2 hours ago  ·  1 h in total"),
            (
                24 * hour,
                9 * hour + 65,
                "Played 1 day ago  ·  9 h 1 min in total",
            ),
            (
                90 * hour,
                38 * hour + 600,
                "Played 3 days ago  ·  38 h in total",
            ),
        ] {
            assert_eq!(played(ago, total), expected);
        }
        for (days, expected) in [
            (29, "29 days ago"),
            (30, "1 month ago"),
            (359, "11 months ago"),
            (360, "1 year ago"),
            (729, "1 year ago"),
            (730, "2 years ago"),
        ] {
            assert_eq!(ago(days * 24 * hour), expected);
        }
        assert_eq!(sentence("just now"), "Just now");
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
