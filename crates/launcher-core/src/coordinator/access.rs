use super::{Client, Coordinator, Grants, Inner, Instances, Refusal};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientId(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestId(u64);

/// Actions apply to every instance the client may use, and instances to every action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Search,
    Versions,
    Play,
    Read,
    Edit,
    Create,
    /// Editing does not include it.
    Delete,
    Select,
    Accounts,
    /// Java, memory and JVM options, which can run other code on the PC.
    Java,
    Window,
    Instance(i64),
    /// Revoking it removes access to every instance.
    AllInstances,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessRequest {
    pub id: RequestId,
    pub client: ClientId,
    pub caller: String,
    pub permission: Permission,
}

/// What one client may do now, shared by its copies and its work.
pub(super) struct Access {
    pub id: ClientId,
    pub caller: String,
    pub owner: bool,
    /// It accepted that memory may run short. For the owner, see `Inner`.
    pub crowded: AtomicBool,
    rights: Mutex<Rights>,
}

pub(super) struct Rights {
    pub grants: Grants,
    requests: Vec<(RequestId, Permission)>,
    pub changed: u64,
}

impl Access {
    /// Locked before the queues and the board. A revocation waits for it, so admit and deliver
    /// work while holding it, and never call code of the client.
    pub fn rights(&self) -> MutexGuard<'_, Rights> {
        self.rights.lock().unwrap()
    }
}

impl Grants {
    fn action(&mut self, permission: Permission) -> Option<&mut bool> {
        Some(match permission {
            Permission::Search => &mut self.search,
            Permission::Versions => &mut self.versions,
            Permission::Play => &mut self.play,
            Permission::Read => &mut self.read,
            Permission::Edit => &mut self.edit,
            Permission::Create => &mut self.create,
            Permission::Delete => &mut self.delete,
            Permission::Select => &mut self.select,
            Permission::Accounts => &mut self.accounts,
            Permission::Java => &mut self.java,
            Permission::Window => &mut self.window,
            Permission::Instance(_) | Permission::AllInstances => return None,
        })
    }

    fn has(&self, permission: Permission) -> bool {
        match permission {
            Permission::Search => self.search,
            Permission::Versions => self.versions,
            Permission::Play => self.play,
            Permission::Read => self.read,
            Permission::Edit => self.edit,
            Permission::Create => self.create,
            Permission::Delete => self.delete,
            Permission::Select => self.select,
            Permission::Accounts => self.accounts,
            Permission::Java => self.java,
            Permission::Window => self.window,
            Permission::Instance(id) => self.instance(id),
            Permission::AllInstances => self.instances == Instances::All,
        }
    }

    fn allow(&mut self, permission: Permission) {
        if let Some(action) = self.action(permission) {
            *action = true;
        } else if let Permission::Instance(id) = permission {
            if !self.instance(id)
                && let Instances::Only(ids) = &mut self.instances
            {
                ids.push(id);
            }
        } else {
            self.instances = Instances::All;
        }
    }

    /// `known` are the instances that exist now. A client that had all of them keeps only
    /// the others, without the ones created later.
    fn revoke(&mut self, permission: Permission, known: Vec<i64>) {
        if let Some(action) = self.action(permission) {
            *action = false;
            return;
        }
        let mut ids = match (&self.instances, permission) {
            (_, Permission::AllInstances) => vec![],
            (Instances::All, _) => known,
            (Instances::Only(ids), _) => ids.clone(),
        };
        ids.retain(|id| permission != Permission::Instance(*id));
        self.instances = Instances::Only(ids);
    }
}

impl Coordinator {
    pub fn client(&self, caller: &str, grants: Grants) -> Client {
        self.0.clone().connect(caller, grants, false)
    }

    /// Has every permission, and decides those of the other clients.
    pub fn owner(&self, caller: &str) -> Client {
        self.0.clone().connect(caller, Grants::owner(), true)
    }
}

impl Inner {
    fn connect(self: Arc<Self>, caller: &str, grants: Grants, owner: bool) -> Client {
        let access = Arc::new(Access {
            id: ClientId(self.ids.fetch_add(1, Ordering::Relaxed) + 1),
            caller: caller.into(),
            owner,
            crowded: AtomicBool::new(false),
            rights: Mutex::new(Rights {
                grants,
                requests: vec![],
                changed: 0,
            }),
        });
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|client| client.strong_count() > 0);
        clients.push(Arc::downgrade(&access));
        drop(clients);
        Client {
            inner: self,
            access,
        }
    }

    /// Work keeps its client here until it ends.
    fn connected(&self) -> Vec<Arc<Access>> {
        let clients = self.clients.lock().unwrap();
        clients
            .iter()
            .filter_map(|client| client.upgrade())
            .collect()
    }

    /// Wakes the clients of these instances, which may not see the work that changed them.
    pub(super) fn announce_instances(&self, ids: &[i64]) {
        for access in self.connected() {
            let mut rights = access.rights();
            if ids.iter().any(|id| rights.grants.instance(*id)) {
                rights.changed = self.board.touch();
            }
        }
    }

    /// Wakes the clients that may read the defaults.
    pub(super) fn announce_settings(&self) {
        for access in self.connected() {
            let mut rights = access.rights();
            if rights.grants.read {
                rights.changed = self.board.touch();
            }
        }
    }

    /// Wakes the owner and the client concerned.
    fn announce(&self, client: ClientId) {
        for access in self.connected() {
            if access.owner || access.id == client {
                access.rights().changed = self.board.touch();
            }
        }
    }
}

impl Client {
    pub fn id(&self) -> ClientId {
        self.access.id
    }

    pub fn has(&self, permission: Permission) -> bool {
        self.access.rights().grants.has(permission)
    }

    /// `None` means the client already has it. Asking again returns the open request.
    pub fn request_access(&self, permission: Permission) -> Option<RequestId> {
        let mut rights = self.access.rights();
        if rights.grants.has(permission) {
            return None;
        }
        if let Some((id, _)) = rights.requests.iter().find(|(_, p)| *p == permission) {
            return Some(*id);
        }
        let id = RequestId(self.inner.ids.fetch_add(1, Ordering::Relaxed) + 1);
        rights.requests.push((id, permission));
        drop(rights);
        self.inner.announce(self.access.id);
        Some(id)
    }

    /// Open requests: all of them for the owner, and only its own for another client.
    pub fn access_requests(&self) -> Vec<AccessRequest> {
        let mut list = vec![];
        for access in self.inner.connected() {
            if !self.access.owner && access.id != self.access.id {
                continue;
            }
            let rights = access.rights();
            list.extend(
                rights
                    .requests
                    .iter()
                    .map(|&(id, permission)| AccessRequest {
                        id,
                        client: access.id,
                        caller: access.caller.clone(),
                        permission,
                    }),
            );
        }
        list
    }

    /// Only for the owner. Each request is decided once.
    pub fn decide_access(&self, request: RequestId, allow: bool) -> Result<(), Refusal> {
        if !self.access.owner {
            return Err(Refusal::Denied);
        }
        for access in self.inner.connected() {
            let mut rights = access.rights();
            let Some(i) = rights.requests.iter().position(|(id, _)| *id == request) else {
                continue;
            };
            let (_, permission) = rights.requests.remove(i);
            if allow {
                rights.grants.allow(permission);
            }
            drop(rights);
            self.inner.announce(access.id);
            return Ok(());
        }
        Err(Refusal::MissingRequest)
    }

    /// Only for the owner. Stops the work of that client that needed the permission.
    /// False means it did not have it.
    pub fn revoke_access(&self, client: ClientId, permission: Permission) -> Result<bool, Refusal> {
        if !self.access.owner {
            return Err(Refusal::Denied);
        }
        let inner = &self.inner;
        let Some(access) = inner.connected().into_iter().find(|a| a.id == client) else {
            return Ok(false);
        };
        if access.owner {
            return Err(Refusal::OwnerAccess);
        }
        let known = {
            let loaded = inner.loaded.lock().unwrap();
            let items = loaded.iter().flat_map(|loaded| &loaded.items);
            items.map(|item| item.id).collect()
        };
        let mut rights = access.rights();
        // Revoking every instance also takes the ones allowed one by one.
        let some = permission == Permission::AllInstances
            && rights.grants.instances != Instances::Only(vec![]);
        if !some && !rights.grants.has(permission) {
            return Ok(false);
        }
        rights.grants.revoke(permission, known);
        let stopped = inner
            .board
            .revoke(client, |work| rights.grants.covers(work));
        drop(rights);
        for task in stopped {
            let _ = inner.queue.cancel(task) || inner.library.cancel(task);
        }
        inner.announce(client);
        Ok(true)
    }
}
