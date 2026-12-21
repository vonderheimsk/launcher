use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub minecraft: String,
    pub loader: Option<Loader>,
    pub preset: Option<Preset>,
    pub overrides: Overrides,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loader {
    pub family: String,
    pub build: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    WaystonesV1,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overrides {
    pub java: Option<Java>,
    pub min_mib: Option<u32>,
    pub max_mib: Option<u32>,
    pub jvm_args: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
            Some(l) => format!("{} · {} {}", self.minecraft, l.family, l.build),
            None => format!("Vanilla {}", self.minecraft),
        }
    }

    pub fn playable(&self) -> bool {
        self.validate().is_ok()
            && self.overrides == Overrides::default()
            && (self.loader.is_none() || *self == Self::reference(true))
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid(&self.minecraft)
            || self.loader.as_ref().is_some_and(|l| {
                !valid(&l.family) || !valid(&l.build) || l.family.eq_ignore_ascii_case("Vanilla")
            })
        {
            return Err("Invalid Minecraft or loader identifier.");
        }
        if self.preset.is_some() {
            let pinned = Self::reference(true);
            if self.minecraft != pinned.minecraft || self.loader != pinned.loader {
                return Err(
                    "The Waystones preset requires Minecraft 1.21.1 and NeoForge 21.1.172.",
                );
            }
        }
        let o = &self.overrides;
        let max = o
            .max_mib
            .unwrap_or(u32::from(crate::metadata::MAX_HEAP_GIB) * 1024);
        if max == 0 || o.min_mib.is_some_and(|m| m == 0 || m > max) {
            return Err("Invalid memory limits.");
        }
        let java_ok = match &o.java {
            None | Some(Java::Automatic) => true,
            Some(Java::Distribution { name, version }) => valid(name) && valid(version),
            Some(Java::Local(path)) => valid(path) && std::path::Path::new(path).is_absolute(),
        };
        if !java_ok
            || o.jvm_args
                .as_ref()
                .is_some_and(|args| args.iter().any(|arg| !valid(arg)))
        {
            return Err("Invalid Java settings.");
        }
        Ok(())
    }
}
