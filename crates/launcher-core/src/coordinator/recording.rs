//! Records a game while it is open, on a thread of its own so that it never delays the game.
use super::Inner;
use crate::i18n;
use crate::runs::{End, Run, Runs};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

/// The most that a launcher ended by force can lose.
const SAVE_EVERY: Duration = match cfg!(test) {
    true => Duration::from_millis(20),
    false => Duration::from_secs(60),
};

#[derive(Clone, Copy)]
struct Moment {
    date: i64,
    awake: Duration,
}

impl Moment {
    fn now(inner: &Inner) -> Self {
        Self {
            date: inner.games.date(),
            awake: inner.games.awake(),
        }
    }
}

pub(super) struct Recording {
    inner: Arc<Inner>,
    end: Sender<(Moment, End)>,
    saver: JoinHandle<Result<(), String>>,
}

impl Recording {
    /// Call as soon as the game process exists.
    pub fn start(inner: &Arc<Inner>, instance: i64) -> Self {
        let start = Moment::now(inner);
        let (end, ended) = channel();
        let saves = inner.clone();
        let saver = std::thread::spawn(move || {
            let mut run = Run {
                id: 0,
                instance,
                started: start.date,
                ended: start.date,
                seconds: 0,
                end: None,
            };
            let mut save = |at: Moment, end| {
                run.ended = at.date;
                run.seconds = at.awake.saturating_sub(start.awake).as_secs() as i64;
                run.end = end;
                saves.save_run(&mut run)
            };
            // One that fails is repeated by the next.
            if save(start, None).is_ok() {
                saves.announce_instances(&[instance]);
            }
            loop {
                match ended.recv_timeout(SAVE_EVERY) {
                    Err(RecvTimeoutError::Timeout) => {
                        let _ = save(Moment::now(&saves), None);
                    }
                    Ok((at, end)) => return save(at, Some(end)),
                    Err(RecvTimeoutError::Disconnected) => {
                        return save(Moment::now(&saves), Some(End::Unknown));
                    }
                }
            }
        });
        Self {
            inner: inner.clone(),
            end,
            saver,
        }
    }

    /// Returns once the end is saved, or with the reason why it was not.
    pub fn finish(self, end: End) -> Result<(), String> {
        let _ = self.end.send((Moment::now(&self.inner), end));
        let saved = self.saver.join();
        saved.unwrap_or_else(|_| Err(i18n::TASK_INTERRUPTED.into()))
    }
}

impl Inner {
    fn save_run(&self, run: &mut Run) -> Result<(), String> {
        let saved = self.store.save_run(run);
        if let Ok(id) = saved {
            run.id = id;
        }
        if let Some(loaded) = &mut *self.loaded.lock().unwrap() {
            let known = loaded.runs.iter_mut().find(|known| known.id == run.id);
            match known {
                Some(known) if saved.is_ok() => *known = run.clone(),
                // What the library has of it, as the next start will read it.
                Some(known) if run.end.is_some() => known.end = Some(End::Unknown),
                None if saved.is_ok() => loaded.runs.push(run.clone()),
                _ => {}
            }
        }
        saved.map(drop)
    }

    pub(super) fn runs(&self, instance: i64) -> Option<Runs> {
        let loaded = self.loaded.lock().unwrap();
        let loaded = loaded.as_ref()?;
        let known = loaded.items.iter().any(|item| item.id == instance);
        let theirs = loaded.runs.iter().filter(|run| run.instance == instance);
        known.then(|| Runs(theirs.cloned().collect()))
    }
}
