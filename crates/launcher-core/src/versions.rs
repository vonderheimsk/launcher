#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Release,
    Snapshot,
    PreRelease,
    Candidate,
    Alpha,
    Beta,
    Other,
}

impl Kind {
    pub fn classify(id: &str, channel: &str) -> Self {
        match channel {
            "release" => Self::Release,
            "old_alpha" => Self::Alpha,
            "old_beta" => Self::Beta,
            "snapshot" => {
                let lower = id.to_ascii_lowercase();
                let prefix = lower.trim_end_matches(|c: char| c.is_ascii_digit());
                if prefix.len() < lower.len() {
                    match prefix.trim_end_matches(['-', ' ']) {
                        p if p.ends_with("-pre") || p.ends_with(" pre-release") => {
                            return Self::PreRelease;
                        }
                        p if p.ends_with("-rc") || p.ends_with(" release candidate") => {
                            return Self::Candidate;
                        }
                        _ => {}
                    }
                }
                Self::Snapshot
            }
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Snapshot => "Snapshot",
            Self::PreRelease => "Pre-release",
            Self::Candidate => "Release candidate",
            Self::Alpha => "Alpha",
            Self::Beta => "Beta",
            Self::Other => "Other",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Version {
    pub id: String,
    pub kind: Kind,
}

impl Version {
    pub fn matches(&self, lowercase: &str, kind: Option<Kind>) -> bool {
        kind.is_none_or(|k| k == self.kind) && self.id.to_ascii_lowercase().contains(lowercase)
    }
}

#[test]
fn version_filters() {
    use Kind::*;
    for (id, channel, expected) in [
        ("1.21.1", "release", Release),
        ("1.14 Pre-Release 5", "snapshot", PreRelease),
        ("26.4-pre-3", "snapshot", PreRelease),
        ("1.20-pre1", "snapshot", PreRelease),
        ("1.21-rc1", "snapshot", Candidate),
        ("26.4-rc-2", "snapshot", Candidate),
        ("24w14a", "snapshot", Snapshot),
        ("b1.7.3", "old_beta", Beta),
        ("a1.2", "old_alpha", Alpha),
        ("new", "unknown", Other),
    ] {
        let version = Version {
            id: id.into(),
            kind: Kind::classify(id, channel),
        };
        assert!(version.matches(&id.to_ascii_lowercase(), Some(expected)));
        assert!(!version.matches("missing", None));
    }
}
