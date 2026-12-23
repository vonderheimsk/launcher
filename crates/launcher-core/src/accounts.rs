use crate::{Instance, i18n, library::Revision};

/// The accounts as stored, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
    pub accounts: Vec<(i64, String)>,
    pub default: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub default: bool,
    /// Instances that keep this account.
    pub own: Vec<i64>,
    /// Instances that use it because it is the default.
    pub followers: Vec<i64>,
}

/// The accounts a client may see, with who uses them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accounts {
    pub list: Vec<Account>,
    pub revision: Revision,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountChange {
    Create(String),
    Rename(i64, String),
    /// The instances that keep it follow the default from then on.
    Remove(i64),
    SetDefault(i64),
}

impl Roster {
    /// The account behind a choice. `None` follows the default.
    pub fn resolve(&self, choice: Option<i64>) -> Option<&(i64, String)> {
        let id = choice.or(self.default)?;
        self.accounts.iter().find(|(account, _)| *account == id)
    }

    pub fn player(&self, choice: Option<i64>) -> Result<&str, &'static str> {
        match self.resolve(choice) {
            Some((_, name)) => Ok(name),
            None if choice.is_none() => Err(i18n::NO_ACCOUNT),
            None => Err(i18n::ACCOUNT_MISSING),
        }
    }

    pub fn view(&self, items: &[Instance]) -> Accounts {
        let using = |choice: Option<i64>| {
            let mut ids: Vec<_> = items
                .iter()
                .filter(|item| item.account == choice)
                .map(|item| item.id)
                .collect();
            ids.sort_unstable();
            ids
        };
        let account = |(id, name): &(i64, String)| {
            let default = self.default == Some(*id);
            Account {
                id: *id,
                name: name.clone(),
                default,
                own: using(Some(*id)),
                followers: if default { using(None) } else { vec![] },
            }
        };
        Accounts::new(self.accounts.iter().map(account).collect())
    }
}

impl Account {
    pub fn used(&self) -> bool {
        !self.own.is_empty() || !self.followers.is_empty()
    }
}

impl Accounts {
    fn new(list: Vec<Account>) -> Self {
        let revision = Revision::of(
            &list
                .iter()
                .map(|a| (a.id, &a.name, a.default, &a.own, &a.followers))
                .collect::<Vec<_>>(),
        );
        Self { list, revision }
    }

    /// Without the accounts that no visible instance uses.
    pub(crate) fn only_used(self) -> Self {
        Self::new(self.list.into_iter().filter(Account::used).collect())
    }

    pub fn get(&self, id: i64) -> Option<&Account> {
        self.list.iter().find(|account| account.id == id)
    }

    pub fn default(&self) -> Option<&Account> {
        self.list.iter().find(|account| account.default)
    }

    /// The default stays while another account or an instance needs it.
    pub fn removable(&self, account: &Account) -> bool {
        !account.default || self.list.len() == 1 && !account.used()
    }

    /// The instances that would get another player.
    pub fn affected(&self, change: &AccountChange) -> Vec<i64> {
        let account = |id: &i64| self.get(*id).into_iter();
        match change {
            AccountChange::Create(_) => vec![],
            AccountChange::Rename(id, _) => account(id)
                .flat_map(|a| a.own.iter().chain(&a.followers))
                .copied()
                .collect(),
            AccountChange::Remove(id) => account(id).flat_map(|a| a.own.clone()).collect(),
            AccountChange::SetDefault(id) => {
                let current = self.default().filter(|current| current.id != *id);
                current.map(|a| a.followers.clone()).unwrap_or_default()
            }
        }
    }
}
