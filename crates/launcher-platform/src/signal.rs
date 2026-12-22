//! One local signal per data folder. It only means "show the window".
use sha1_smol::Sha1;
use std::{
    io,
    path::Path,
    ptr::null,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
    },
    System::Threading::{
        CreateEventW, CreateMutexW, INFINITE, ReleaseMutex, SetEvent, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
};

const ANSWER: Duration = Duration::from_millis(100);

struct Object(HANDLE);

// Windows allows these handles in any thread.
unsafe impl Send for Object {}
unsafe impl Sync for Object {}

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain([0]).collect()
}

impl Object {
    fn new(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    /// The flag tells whether another process already has this event.
    fn event(name: &str) -> io::Result<(Self, bool)> {
        let handle = unsafe { CreateEventW(null(), 0, 0, wide(name).as_ptr()) };
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        Ok((Self::new(handle)?, exists))
    }

    fn mutex(name: &str) -> io::Result<Self> {
        Self::new(unsafe { CreateMutexW(null(), 0, wide(name).as_ptr()) })
    }

    fn set(&self) {
        unsafe { SetEvent(self.0) };
    }

    fn take(&self, wait: u32) -> bool {
        let result = unsafe { WaitForSingleObject(self.0, wait) };
        result == WAIT_OBJECT_0 || result == WAIT_ABANDONED
    }
}

#[derive(Default)]
struct State {
    asked: bool,
    closed: bool,
}

#[derive(Clone)]
pub struct Signal {
    event: Arc<Object>,
    state: Arc<Mutex<State>>,
}

pub enum Claim {
    /// No other launcher uses this folder.
    First(Signal),
    /// The running launcher shows its window.
    Shown,
    /// Another launcher exists but does not answer.
    Unreachable,
}

fn names(root: &Path) -> (String, String) {
    let folder = root.parent().and_then(|p| p.canonicalize().ok());
    let folder = folder.map_or(root.to_owned(), |p| p.join(root.file_name().unwrap()));
    let id = Sha1::from(folder.to_string_lossy().to_lowercase()).digest();
    (
        format!("Local\\launcher-show-{id}"),
        format!("Local\\launcher-ask-{id}"),
    )
}

/// Asks the running launcher to show its window, or takes its place once it exits.
pub fn claim(root: &Path, wait: Duration) -> Claim {
    let (show, ask) = names(root);
    let until = Instant::now() + wait;
    // One at a time, so nobody takes a signal meant for the first process.
    let Ok(turn) = Object::mutex(&ask) else {
        return Claim::Unreachable;
    };
    if !turn.take(wait.as_millis() as u32) {
        return Claim::Unreachable;
    }
    let claim = loop {
        let Ok((event, exists)) = Object::event(&show) else {
            break Claim::Unreachable;
        };
        if !exists {
            break Claim::First(Signal {
                event: Arc::new(event),
                state: Arc::default(),
            });
        }
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        event.set();
        std::thread::sleep(ANSWER);
        if !event.take(0) {
            break Claim::Shown;
        }
        if Instant::now() > until {
            break Claim::Unreachable;
        }
    };
    unsafe { ReleaseMutex(turn.0) };
    claim
}

impl Signal {
    /// Calls `show` for each request until `close`.
    pub fn listen(&self, show: impl Fn() + Send + 'static) {
        let signal = self.clone();
        std::thread::spawn(move || {
            while signal.event.take(INFINITE) {
                let mut state = signal.state.lock().unwrap();
                if state.closed {
                    // Not taken, so the other process keeps trying.
                    signal.event.set();
                    return;
                }
                state.asked = true;
                drop(state);
                show();
            }
        });
    }

    pub fn answered(&self) {
        self.state.lock().unwrap().asked = false;
    }

    /// Call before exiting. False means someone asked for the window first.
    pub fn close(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        state.closed = !state.asked;
        state.closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    const SHORT: Duration = Duration::from_millis(300);

    fn folder(name: &str) -> std::path::PathBuf {
        let name = format!("launcher-signal-{name}-{}", std::process::id());
        std::env::temp_dir().join(name).join("data")
    }

    #[test]
    fn only_the_first_launcher_of_a_folder_opens() {
        let root = folder("one");
        let Claim::First(first) = claim(&root, SHORT) else {
            panic!("the folder was free");
        };
        assert!(matches!(claim(&root, SHORT), Claim::Unreachable));
        assert!(matches!(claim(&folder("two"), SHORT), Claim::First(_)));

        let (tx, rx) = channel();
        first.listen(move || tx.send(()).unwrap());
        assert!(matches!(claim(&root, SHORT), Claim::Shown));
        rx.recv_timeout(SHORT).unwrap();
        assert!(!first.close());
        first.answered();
        assert!(first.close());
        assert!(matches!(claim(&root, SHORT), Claim::Unreachable));
    }

    #[test]
    fn an_exiting_launcher_is_replaced_once() {
        let root = folder("exit");
        let Claim::First(first) = claim(&root, SHORT) else {
            panic!("the folder was free");
        };
        first.listen(|| panic!("closed"));
        assert!(first.close());
        let wait = Duration::from_secs(20);
        let (tx, rx) = channel();
        for _ in 0..3 {
            let (root, tx) = (root.clone(), tx.clone());
            std::thread::spawn(move || {
                let claim = claim(&root, wait);
                if let Claim::First(signal) = &claim {
                    signal.listen(|| {});
                }
                tx.send(claim).unwrap();
            });
        }
        std::thread::sleep(SHORT);
        drop(first);
        let claims: Vec<_> = (0..3).map(|_| rx.recv_timeout(wait).unwrap()).collect();
        let count = |of: fn(&Claim) -> bool| claims.iter().filter(|c| of(c)).count();
        assert_eq!(count(|c| matches!(c, Claim::First(_))), 1);
        assert_eq!(count(|c| matches!(c, Claim::Shown)), 2);
    }
}
