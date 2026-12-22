use crate::{Instance, config::Configuration, queue::Stop};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Computed from the contents, so equal contents share a revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub instance: i64,
    pub revision: Revision,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub player: String,
    pub config: Configuration,
}

impl Draft {
    pub fn validated(&self, id: i64) -> Result<Instance, &'static str> {
        let mut item = Instance::validated(id, &self.name, &self.player)?;
        self.config.validate()?;
        item.config = self.config.clone();
        Ok(item)
    }
}

impl Instance {
    pub fn revision(&self) -> Revision {
        let mut hasher = DefaultHasher::new();
        (&self.name, &self.player, &self.config).hash(&mut hasher);
        Revision(hasher.finish())
    }

    pub fn target(&self) -> Target {
        Target {
            instance: self.id,
            revision: self.revision(),
        }
    }
}

/// Protected data. The coordinator authorizes every call and makes one at a time.
pub trait Store: Send + Sync {
    /// `None` reads everything, selected instance first. IDs read only those rows.
    fn load(&self, only: Option<&[i64]>) -> Result<Vec<Instance>, String>;
    fn create(&self, draft: &Draft, select: bool) -> Result<Instance, String>;
    fn edit(&self, target: Target, draft: &Draft) -> Result<Instance, Stop>;
    fn resolve(&self, target: Target, select: bool) -> Result<Instance, Stop>;
    fn select(&self, instance: i64) -> Result<(), String>;
}
