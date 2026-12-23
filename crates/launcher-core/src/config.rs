use crate::{
    i18n,
    jvm::{self, Memory},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub minecraft: String,
    pub loader: Option<Loader>,
    pub preset: Option<Preset>,
    pub overrides: Overrides,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loader {
    pub family: String,
    pub build: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Preset {
    WaystonesV1,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overrides {
    pub java: Option<Java>,
    pub min_mib: Option<u32>,
    pub max_mib: Option<u32>,
    /// An empty list means none, even if the default has some.
    pub jvm_args: Option<Vec<String>>,
}

impl Overrides {
    /// Minimum and maximum are one choice. `None` follows the default.
    pub fn memory(&self) -> Option<Memory> {
        let min_mib = self.min_mib;
        self.max_mib.map(|max_mib| Memory { min_mib, max_mib })
    }

    pub fn set_memory(&mut self, own: Option<Memory>) {
        self.max_mib = own.map(|memory| memory.max_mib);
        self.min_mib = own.and_then(|memory| memory.min_mib);
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        match self.memory() {
            Some(memory) => memory.validate()?,
            None if self.min_mib.is_some() => return Err(i18n::MEMORY_NEEDS_MAXIMUM),
            None => {}
        }
        let java_ok = match &self.java {
            None | Some(Java::Automatic) => true,
            Some(Java::Distribution { name, version }) => valid(name) && valid(version),
            Some(Java::Local(path)) => valid(path) && std::path::Path::new(path).is_absolute(),
        };
        if !java_ok {
            return Err(i18n::INVALID_JAVA);
        }
        jvm::check(self.jvm_args.as_deref().unwrap_or_default())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Java {
    Automatic,
    Distribution { name: String, version: String },
    Local(String),
}

fn valid(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

impl Configuration {
    pub fn reference(waystones: bool) -> Self {
        Self {
            minecraft: "1.21.1".into(),
            loader: waystones.then(|| Loader {
                family: "NeoForge".into(),
                build: "21.1.172".into(),
            }),
            preset: waystones.then_some(Preset::WaystonesV1),
            overrides: Overrides::default(),
        }
    }

    pub fn label(&self) -> String {
        match &self.loader {
            Some(l) => i18n::with_loader(&self.minecraft, &l.family, &l.build),
            None => i18n::vanilla(&self.minecraft),
        }
    }

    pub fn playable(&self) -> bool {
        self.validate().is_ok()
            && self.overrides.java.is_none()
            && (self.loader.is_none() || self.preset.is_some())
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid(&self.minecraft)
            || self.loader.as_ref().is_some_and(|l| {
                !valid(&l.family) || !valid(&l.build) || l.family.eq_ignore_ascii_case("Vanilla")
            })
        {
            return Err(i18n::INVALID_IDENTIFIER);
        }
        if self.preset.is_some() {
            let pinned = Self::reference(true);
            if self.minecraft != pinned.minecraft || self.loader != pinned.loader {
                return Err(i18n::PRESET_REQUIRES);
            }
        }
        self.overrides.validate()
    }
}
