//! The place that the island of an instance shows.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Workshop,
    Cherry,
    Lake,
    Nether,
    Desert,
    Igloo,
}

impl Place {
    pub const ALL: [Self; 6] = [
        Self::Workshop,
        Self::Cherry,
        Self::Lake,
        Self::Nether,
        Self::Desert,
        Self::Igloo,
    ];

    /// As stored. Never change one.
    pub fn id(self) -> &'static str {
        match self {
            Self::Workshop => "workshop",
            Self::Cherry => "cherry",
            Self::Lake => "lake",
            Self::Nether => "nether",
            Self::Desert => "desert",
            Self::Igloo => "igloo",
        }
    }

    /// `None` for a place that this build does not know.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.id() == id)
    }

    /// The name decides among the places that the library uses least.
    pub fn pick(name: &str, used: impl IntoIterator<Item = Self>) -> Self {
        let mut counts = [0usize; Self::ALL.len()];
        for place in used {
            counts[place as usize] += 1;
        }
        let least = counts.into_iter().min().unwrap_or_default();
        let hash = name
            .trim()
            .to_lowercase()
            .bytes()
            .fold(2_166_136_261u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
            });
        let from = hash as usize % Self::ALL.len();
        let mut order = Self::ALL.into_iter().cycle().skip(from);
        order
            .find(|place| counts[*place as usize] == least)
            .unwrap_or(Self::Workshop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_uses_every_place_before_repeating() {
        let mut used = vec![];
        for n in 0..14 {
            used.push(Place::pick(&format!("World {n}"), used.iter().copied()));
        }
        let count = |place| used.iter().filter(|p| **p == place).count();
        assert!(Place::ALL.iter().all(|place| used[..6].contains(place)));
        assert!(
            Place::ALL
                .iter()
                .all(|place| (2..=3).contains(&count(*place)))
        );
    }

    #[test]
    fn the_name_decides_without_capitals_or_spaces_around() {
        assert_eq!(
            Place::pick("Sky", []),
            Place::pick("  sKY ", Place::ALL.into_iter())
        );
        let names = (0..40).map(|n| Place::pick(&n.to_string(), []));
        let names: std::collections::HashSet<_> = names.collect();
        assert_eq!(names.len(), Place::ALL.len());
        assert!(
            Place::ALL
                .iter()
                .all(|p| Place::from_id(p.id()) == Some(*p))
        );
        assert_eq!(Place::from_id("skyblock"), None);
    }
}
