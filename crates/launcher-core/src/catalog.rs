//! Source-independent catalog search and publisher-confirmed identities.
use crate::i18n;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Modrinth,
    CurseForge,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Modrinth => "Modrinth",
            Self::CurseForge => "CurseForge",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loader {
    NeoForge,
    Fabric,
    Forge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Magic,
    Storage,
    Technology,
    Adventure,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Query {
    pub text: String,
    pub version: Option<String>,
    pub loader: Option<Loader>,
    pub category: Option<Category>,
    pub downloads: bool,
    pub page: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub source: Source,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub author: String,
    pub downloads: u64,
}

impl Listing {
    pub fn url(&self) -> String {
        match self.source {
            Source::Modrinth => format!("https://modrinth.com/mod/{}", self.slug),
            Source::CurseForge => {
                format!("https://www.curseforge.com/minecraft/mc-mods/{}", self.slug)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub items: Vec<Listing>,
    pub more: bool,
}

/// Why one source returned no page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    MissingKey,
    Denied,
    RateLimited,
    Unreachable,
    InvalidResponse,
    Interrupted,
}

impl SourceError {
    pub fn message(self) -> &'static str {
        match self {
            Self::MissingKey => i18n::MISSING_KEY,
            Self::Denied => i18n::DENIED,
            Self::RateLimited => i18n::RATE_LIMITED,
            Self::Unreachable => i18n::UNREACHABLE,
            Self::InvalidResponse => i18n::INVALID_RESPONSE,
            Self::Interrupted => i18n::INTERRUPTED,
        }
    }
}

// Publisher IDs from gradle.properties on each project's 1.21.1 branch.
fn linked(a: &Listing, b: &Listing) -> bool {
    let (mr, cf) = match (a.source, b.source) {
        (Source::Modrinth, Source::CurseForge) => (a, b),
        (Source::CurseForge, Source::Modrinth) => (b, a),
        _ => return false,
    };
    matches!(
        (mr.id.as_str(), cf.id.as_str()),
        ("LOpKHB2A", "245755") | ("MBAkmtvl", "531761")
    )
}

pub fn projects<'a>(left: &'a [Listing], right: &'a [Listing]) -> Vec<Vec<&'a Listing>> {
    let mut rows: Vec<Vec<&Listing>> = vec![];
    for rank in 0..left.len().max(right.len()) {
        for item in [left.get(rank), right.get(rank)].into_iter().flatten() {
            if let Some(row) = rows.iter_mut().find(|row| linked(row[0], item)) {
                row.push(item);
            } else {
                rows.push(vec![item]);
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_groups_only_verified_pairs() {
        let listing = |source, id: &str| Listing {
            source,
            id: id.into(),
            slug: id.into(),
            title: "Waystones".into(),
            summary: String::new(),
            author: String::new(),
            downloads: 0,
        };
        let mr = [
            listing(Source::Modrinth, "other"),
            listing(Source::Modrinth, "LOpKHB2A"),
        ];
        let cf = [listing(Source::CurseForge, "245755")];
        let rows = projects(&mr, &cf);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].len(), 2);
        assert_eq!(projects(&mr, &[]).len(), 2);
    }
}
