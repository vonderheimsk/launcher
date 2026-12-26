//! What the header and the list show about the work of every client.
use super::*;
use crate::{
    home::icon,
    loader::noise,
    tasks::{held, title},
};
use gpui::{Div, Path, PathBuilder, Point, Role, canvas, fill, point};
use launcher_core::{
    play::Share,
    tasks::{State, Task, Work},
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// Shorter work stays out of the header, in milliseconds.
const SHORT: u64 = 300;
/// How long the header shows a success, in milliseconds.
const WIN: u64 = 1500;
const BURST: f32 = 700.;
const FLICKER: u64 = 90;
const FRAME: u64 = 33;
const SPARKS: usize = 14;
const PALE: [f32; 3] = [255., 246., 214.];
const DONE: [f32; 3] = [147., 211., 162.];

/// The first one leads in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Lane {
    Running,
    Held,
    Waiting,
    Game,
    /// A preparation or a game, as the latest result of its instance.
    Failed,
    Ended,
}

pub(super) struct Entry {
    pub id: TaskId,
    pub lane: Lane,
    pub work: Work,
    pub instance: Option<i64>,
    pub name: String,
    pub step: String,
    pub reason: Option<String>,
    pub share: Option<Share>,
    pub ended: Option<i64>,
    pub good: bool,
    pub pausable: bool,
    pub cancelable: bool,
}

impl Entry {
    /// A preparation or a game, which has an instance to open.
    pub fn plays(&self) -> bool {
        matches!(self.work, Work::Prepare { .. } | Work::Game { .. })
    }
}

pub(super) struct Monitor {
    pub open: bool,
    /// Every waiting task shows, not only the first ones.
    pub expanded: bool,
    pub focus: FocusHandle,
    /// A preparation or a game failed since the list was open.
    pub missed: bool,
    pub cleared: Vec<TaskId>,
    /// The task that was just moved keeps the focus.
    pub follow: Option<TaskId>,
    pub follow_focus: FocusHandle,
    pub tasks: Vec<Task>,
    /// The Plays whose Java question was asked here.
    pub asked: Vec<TaskId>,
    /// The pointer is over the button, which closes the list by itself.
    pub over: bool,
    since: Vec<(TaskId, Instant)>,
    lead: Option<TaskId>,
    won: Option<(i64, Instant)>,
    beat: Cell<Option<u64>>,
    timer: Option<gpui::Task<()>>,
}

impl Monitor {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        Self {
            open: false,
            expanded: false,
            focus: cx.focus_handle(),
            missed: false,
            cleared: vec![],
            follow: None,
            follow_focus: cx.focus_handle(),
            tasks: vec![],
            asked: vec![],
            over: false,
            since: vec![],
            lead: None,
            won: None,
            beat: Cell::new(None),
            timer: None,
        }
    }

    pub fn update(&mut self, tasks: Vec<Task>) {
        let active = |id: TaskId| tasks.iter().any(|t| t.id == id && t.state.active());
        self.since.retain(|(id, _)| active(*id));
        for task in tasks.iter().filter(|task| task.state.active()) {
            if !self.since.iter().any(|(id, _)| *id == task.id) {
                self.since.push((task.id, Instant::now()));
            }
        }
        self.tasks = tasks;
    }

    /// Files of some game are on their way.
    pub fn preparing(&self) -> bool {
        let mut tasks = self.tasks.iter();
        tasks.any(|task| task.state.active() && matches!(task.work, Work::Prepare { .. }))
    }

    /// The game of the preparation in the header opened.
    pub fn opened(&mut self, play: &Play) {
        if self.lead == Some(play.task) {
            self.won = Some((play.instance, Instant::now()));
        }
    }

    /// Asks for another picture after `ms`, or sooner if something else needs it.
    pub fn beat(&self, ms: u64) {
        let next = self.beat.get().map_or(ms, |next| next.min(ms));
        self.beat.set(Some(next));
    }
}

/// Why the latest Play of an instance stopped, if someone has to know.
fn problem(play: &Play, asked: &[TaskId]) -> Option<String> {
    if play.active() {
        return None;
    }
    let reason = match &play.progress {
        Progress::Failed(reason) => Some(reason.clone()),
        Progress::AskJava(mismatch) if !asked.contains(&play.task) => Some(mismatch.message()),
        _ => None,
    };
    let lost = play.unrecorded.as_deref().map(i18n::unrecorded);
    let lines: Vec<_> = reason.into_iter().chain(lost).collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn instance(work: &Work) -> Option<i64> {
    match work {
        Work::Prepare { instance, .. } | Work::Game { instance, .. } => Some(*instance),
        Work::EditInstance(id)
        | Work::SelectInstance(id)
        | Work::ResolveInstance(id)
        | Work::CheckContents(id)
        | Work::OpenFolder(id) => Some(*id),
        _ => None,
    }
}

impl Launcher {
    /// Thousandths of the game of an instance that are here, by its last preparation.
    pub(super) fn built(&self, id: i64) -> u16 {
        let mut tasks = self.monitor.tasks.iter().rev();
        // One that just started has no share yet, so the one before still counts.
        let last = tasks.find(|task| {
            let of = matches!(&task.work, Work::Prepare { instance, .. } if *instance == id);
            of && (task.share.is_some() || !task.state.active())
        });
        match last.map(|task| (&task.state, task.share)) {
            Some((State::Succeeded, _)) => 1000,
            Some((State::Canceled, _)) => 0,
            Some((_, share)) => share.map_or(0, |share| share.thousandths),
            None => {
                let runs = self.client.runs(id).unwrap_or_default();
                runs.last_played().map_or(0, |_| 1000)
            }
        }
    }

    /// Files of the game of an instance are arriving now.
    pub(super) fn arriving(&self, id: i64) -> bool {
        let mut tasks = self.monitor.tasks.iter();
        tasks.any(|task| {
            let of = matches!(&task.work, Work::Prepare { instance, .. } if *instance == id);
            of && task.state == State::Running
        })
    }

    pub(super) fn problem(&self, play: &Play) -> Option<String> {
        problem(play, &self.monitor.asked)
    }

    /// Everything that the list can show, in its order.
    pub(super) fn entries(&self) -> Vec<Entry> {
        let mut all = vec![];
        for task in &self.monitor.tasks {
            let play = task.attempt.and_then(|attempt| {
                let mut plays = self.plays.iter();
                plays.find(|play| play.attempt == attempt)
            });
            let plays = matches!(task.work, Work::Prepare { .. } | Work::Game { .. });
            let (lane, reason) = match &task.state {
                State::Queued => (Lane::Waiting, None),
                State::Running => (Lane::Running, None),
                State::Pausing | State::Paused => (Lane::Held, None),
                State::Failed(reason) => (Lane::Ended, Some(reason.clone())),
                State::Succeeded | State::Canceled => (Lane::Ended, None),
            };
            // The Play tells it better, or it is the open game.
            let told = match lane {
                Lane::Ended => play.is_some(),
                _ => play.is_some_and(|play| play.progress == Progress::Running),
            };
            let cleared = self.monitor.cleared.contains(&task.id);
            let quiet = lane == Lane::Ended && reason.is_none() && !plays;
            if told || quiet || lane == Lane::Ended && cleared {
                continue;
            }
            let name = match &task.work {
                Work::Prepare { name, .. } | Work::Game { name, .. } => name.clone(),
                work => title(work, &self.items),
            };
            let count = task.progress;
            let count = count.map(|(step, done, total)| i18n::progress(step, done, total));
            let step = match (&task.state, held(&task.state)) {
                (_, Some(held)) => held.into(),
                (State::Succeeded, _) => i18n::PREPARED.into(),
                (State::Canceled, _) => i18n::SETUP_CANCELED.into(),
                (State::Failed(_), _) => i18n::TASK_FAILED.into(),
                (State::Queued, _) => i18n::WAITING.into(),
                _ => count.unwrap_or(i18n::TASK_RUNNING.into()),
            };
            all.push(Entry {
                id: task.id,
                lane,
                instance: instance(&task.work),
                name,
                step,
                share: task.share.filter(|_| lane != Lane::Ended),
                ended: task.ended,
                good: task.state == State::Succeeded,
                pausable: task.pausable(),
                cancelable: task.cancelable,
                work: task.work.clone(),
                reason,
            });
        }
        for play in &self.plays {
            let game = play.progress == Progress::Running;
            let Some(item) = self.item(play.instance) else {
                continue;
            };
            let cleared = self.monitor.cleared.contains(&play.task);
            if play.active() && !game || cleared && !game {
                continue;
            }
            let reason = self.problem(play);
            let setup = self.monitor.tasks.iter().find(|task| task.id == play.task);
            let stopped = setup.filter(|task| task.state != State::Succeeded);
            let (lane, step) = match play.progress {
                _ if reason.is_some() => (Lane::Failed, i18n::TASK_FAILED),
                Progress::Running => (Lane::Game, i18n::IN_GAME),
                Progress::Finished => (Lane::Ended, i18n::GAME_CLOSED),
                _ => (Lane::Ended, i18n::SETUP_CANCELED),
            };
            let (instance, name) = (play.instance, item.name);
            all.push(Entry {
                id: play.task,
                lane,
                instance: Some(instance),
                step: step.into(),
                share: stopped
                    .filter(|_| lane == Lane::Failed)
                    .and_then(|t| t.share),
                ended: play.ended,
                good: play.progress == Progress::Finished,
                pausable: false,
                cancelable: false,
                work: Work::Prepare {
                    instance,
                    name: name.clone(),
                },
                name,
                reason,
            });
        }
        all.sort_by_key(|entry| {
            let newest = std::cmp::Reverse((entry.ended, entry.id.get()));
            (entry.lane, (entry.lane == Lane::Ended).then_some(newest))
        });
        all
    }

    /// Whether `by` may take this result off the list.
    pub(super) fn clear_tasks(&mut self, by: &Client, task: Option<TaskId>) -> Done {
        let (tasks, plays) = (by.tasks(), by.plays());
        let known = |id: TaskId| {
            let task = tasks.iter().any(|t| t.id == id && !t.state.active());
            task || plays.iter().any(|play| play.task == id && !play.active())
        };
        let entries = self.entries();
        let entries = entries.iter().filter(|entry| match task {
            Some(id) => entry.id == id && matches!(entry.lane, Lane::Ended | Lane::Failed),
            None => entry.lane == Lane::Ended,
        });
        let gone: Vec<_> = entries.map(|e| e.id).filter(|id| known(*id)).collect();
        if gone.is_empty() {
            return Err(Refusal::Unavailable);
        }
        // Another Play of the instance would show the other task of this one.
        let attempts = self.plays.iter().filter(|play| gone.contains(&play.task));
        let attempts: Vec<_> = attempts.map(|play| Some(play.attempt)).collect();
        let same = self.monitor.tasks.iter();
        let same = same.filter(|t| attempts.contains(&t.attempt)).map(|t| t.id);
        let same: Vec<_> = same.collect();
        self.monitor.cleared.extend(gone.into_iter().chain(same));
        let kept = |id: &TaskId| {
            self.monitor.tasks.iter().any(|t| t.id == *id)
                || self.plays.iter().any(|play| play.task == *id)
        };
        let cleared: Vec<_> = self.monitor.cleared.iter().copied().filter(kept).collect();
        self.monitor.cleared = cleared;
        if !self.entries().iter().any(|e| e.lane == Lane::Failed) {
            self.monitor.missed = false;
        }
        Ok(())
    }

    pub(super) fn summary(&self, entries: &[Entry]) -> String {
        let lanes = [
            Lane::Game,
            Lane::Running,
            Lane::Held,
            Lane::Waiting,
            Lane::Failed,
        ];
        i18n::task_summary(lanes.map(|lane| entries.iter().filter(|e| e.lane == lane).count()))
    }

    /// The time of an open game, which changes each second while it shows.
    pub(super) fn open_time(&self, instance: i64) -> Div {
        self.monitor.beat(1000);
        let seconds = self.client.open_for(instance).unwrap_or(0);
        small(i18n::clock(seconds), GOOD).flex_shrink_0()
    }

    /// The block of an instance, or the picture of the tasks.
    pub(super) fn block(
        &self,
        instance: Option<i64>,
        side: f32,
        window: &Window,
        cx: &gpui::App,
    ) -> gpui::AnyElement {
        match instance {
            Some(id) => {
                let loader = self.loader.read(cx);
                let block = loader.block(self.style(id), side, window, cx);
                block.into_any_element()
            }
            None => h_flex()
                .size(px(side))
                .flex_shrink_0()
                .justify_center()
                .child(icon("\u{e9d5}").text_size(px(side * 0.62)))
                .into_any_element(),
        }
    }

    /// The first entry that the header shows now.
    fn lead<'a>(&self, entries: &'a [Entry]) -> (Vec<&'a Entry>, bool) {
        let now = Instant::now();
        let shown = entries.iter().filter(|entry| match entry.lane {
            Lane::Game => true,
            Lane::Failed => self.monitor.missed,
            Lane::Ended => false,
            _ => {
                let mut since = self.monitor.since.iter();
                let since = since.find(|(id, _)| *id == entry.id);
                let age = since.map_or(0, |(_, since)| (now - *since).as_millis() as u64);
                if age < SHORT {
                    self.monitor.beat(SHORT - age);
                }
                age >= SHORT
            }
        });
        let shown: Vec<_> = shown.collect();
        let failed = shown.iter().any(|entry| entry.lane == Lane::Failed);
        (shown, failed)
    }

    /// Before each picture.
    pub(super) fn follow_work(&mut self) {
        let long = |(_, since): &mut (i64, Instant)| since.elapsed().as_millis() as u64 >= WIN;
        self.monitor.won.take_if(long);
        let entries = self.entries();
        let lead = self.lead(&entries).0.first().map(|entry| entry.id);
        self.monitor.lead = lead;
    }

    /// After each picture. Nothing moves in a window that nobody can see.
    pub(super) fn keep_time(&mut self, window: &Window, cx: &mut Context<Self>) {
        let next = self.monitor.beat.take().filter(|_| window.is_visible());
        self.monitor.timer = next.map(|ms| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        });
    }

    pub(super) fn monitor(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let entries = self.entries();
        let summary = self.summary(&entries);
        let (shown, failed) = self.lead(&entries);
        let won = self.monitor.won.map(|(id, since)| {
            let ms = since.elapsed().as_secs_f32() * 1000.;
            self.monitor.beat(FRAME);
            (id, ms)
        });
        let lead = shown.first().copied();
        let small_header = window.viewport_size().width <= px(1000.);
        let still = cx.reduce_motion();
        let lane = lead.map(|lead| lead.lane).filter(|_| won.is_none());
        let games: Vec<_> = shown.iter().filter(|e| e.lane == Lane::Game).collect();
        let only_games = lane == Some(Lane::Game);
        let busy = shown.iter().filter(|e| e.lane <= Lane::Game).count();
        let more = match won {
            // Its own game does not count.
            Some((id, _)) => shown
                .iter()
                .filter(|e| e.lane <= Lane::Game)
                .filter(|e| !(e.lane == Lane::Game && e.instance == Some(id)))
                .count(),
            None if only_games || lane == Some(Lane::Failed) => 0,
            None => busy.saturating_sub(1),
        };
        let name = |id: i64| self.item(id).map_or(String::new(), |item| item.name);
        let says = match (won, lead) {
            (Some(_), _) => i18n::READY.into(),
            (_, None) => i18n::TASKS.into(),
            _ if only_games && games.len() > 1 => i18n::games_open(games.len()),
            (_, Some(lead)) => match lead.lane {
                Lane::Running if lead.plays() => {
                    let task = self.monitor.tasks.iter().find(|task| task.id == lead.id);
                    let step = task.and_then(|task| task.progress);
                    step.map_or(i18n::PREPARING, |(step, ..)| step).into()
                }
                Lane::Running => lead.name.clone(),
                _ => lead.step.clone(),
            },
        };
        let about = match (won, lead) {
            (Some((id, _)), _) => i18n::control(&name(id), &says),
            (_, None) => format!("{} (Ctrl+T)", i18n::TASKS),
            _ if only_games && games.len() > 1 => {
                let names: Vec<_> = games.iter().map(|game| game.name.as_str()).collect();
                names.join(", ")
            }
            (_, Some(lead)) if lead.plays() => i18n::control(&lead.name, &says),
            (_, Some(lead)) => lead.name.clone(),
        };
        // The time gains two digits.
        let long = only_games
            && games.len() == 1
            && games[0].instance.and_then(|id| self.client.open_for(id)) >= Some(3600);
        let width = match (won.is_some(), lane) {
            (false, None | Some(Lane::Failed)) if small_header => 36.,
            (false, None) => 98.,
            (false, Some(Lane::Failed)) => 100.,
            _ if small_header && long => 116.,
            _ if small_header => 96.,
            (false, Some(Lane::Game)) => 164.,
            _ => 256.,
        };
        let width = transition("monitor-width", width, 320, window, cx);

        let share = lead.filter(|lead| won.is_none() && lead.lane != Lane::Failed);
        let share = share.and_then(|lead| lead.share);
        let share = share.map(|share| share.thousandths);
        let target = if won.is_some() {
            1.
        } else {
            f32::from(share.unwrap_or(0)) / 1000.
        };
        // Each preparation starts its own line.
        let owner = won.map_or(lead.map_or(0, |lead| lead.id.get()), |_| {
            self.monitor.lead.map_or(0, TaskId::get)
        });
        let (part, moving) = glide(("fuse", owner as usize), target, window, cx);
        if moving {
            self.monitor.beat(FRAME);
        }
        let running = lane == Some(Lane::Running);
        if running && share.is_some() && !still {
            self.monitor.beat(FLICKER);
        }
        let line = match (won, lane) {
            (Some((_, ms)), _) => Some(Line::Won(ms)),
            (_, Some(Lane::Running)) if share.is_some() => Some(Line::On),
            (_, Some(Lane::Held)) if share.is_some() => Some(Line::Held),
            _ => None,
        };
        let flicker = noise_step();
        let fuse = line.map(|line| fuse(part, line, flicker, still));

        let blocks: Vec<_> = match (won, lead) {
            (Some((id, _)), _) => vec![Some(id)],
            (_, None) => vec![None],
            _ if only_games => games.iter().take(3).map(|game| game.instance).collect(),
            (_, Some(lead)) => vec![lead.instance],
        };
        let hop = match won {
            Some((_, ms)) if !still && (300. ..720.).contains(&ms) => {
                -4. * ((ms - 300.) / 420. * std::f32::consts::PI).sin()
            }
            _ => 0.,
        };
        let blocks = blocks.into_iter().enumerate().map(|(i, id)| {
            let block = self.block(id, 24., window, cx);
            div().when(i > 0, |el| el.ml(px(-9.))).child(block)
        });
        let blocks = h_flex().relative().top(px(hop)).children(blocks);
        let dot = failed && lane != Some(Lane::Failed);
        let dot = dot.then(|| {
            div()
                .absolute()
                .right(px(-3.))
                .top(px(-3.))
                .size(px(9.))
                .rounded_full()
                .border_1()
                .border_color(rgb(0x1a1a1c))
                .bg(rgb(ERROR))
        });
        let single = only_games && games.len() == 1;
        let time = lead.filter(|_| single).and_then(|lead| lead.instance);
        let time = time.map(|id| self.open_time(id));
        let count = only_games && games.len() > 1 && small_header;
        let count = count.then(|| small(games.len().to_string(), GOOD));
        let percent = share.map(|share| {
            let ink = if lane == Some(Lane::Held) {
                MUTED
            } else {
                TEXT
            };
            small(i18n::percent(share), ink)
        });
        let unknown = running && share.is_none();
        let unknown = unknown.then(|| self.small_loader.clone());
        let check = won.map(|_| icon("\u{e73e}").text_size(px(13.)).text_color(rgb(GOOD)));
        let idle = won.is_none() && lead.is_none();
        let ink = match lane {
            Some(Lane::Failed) => ERROR,
            _ if idle && !self.monitor.open => MUTED,
            _ => TEXT,
        };
        let fill = match (idle, self.monitor.open || self.monitor.over) {
            (true, false) => 0.,
            (true, true) => 0.08,
            (false, false) => 0.045,
            (false, true) => 0.1,
        };
        let fill = transition("monitor-fill", fill, 200, window, cx);
        let label = match won {
            Some((id, _)) => i18n::control(&name(id), &says),
            None => summary,
        };
        div()
            .id("tasks-button")
            .role(Role::Button)
            .aria_label(i18n::tasks_label(&label))
            .aria_expanded(self.monitor.open)
            .tab_index(0)
            .relative()
            .flex()
            .items_center()
            .flex_shrink_0()
            .w(px(width))
            .h(px(36.))
            .gap(px(9.))
            .pl(px(if idle && !small_header { 10. } else { 6. }))
            // The picture has its own margin on the left.
            .pr(px(match (idle, small_header) {
                (true, false) => 10.,
                (true, true) => 6.,
                _ => 8.,
            }))
            .rounded(px(8.))
            .border_1()
            .border_color(white(if idle { 0. } else { 0.15 }))
            .bg(white(fill))
            .text_color(rgb(ink))
            .cursor_pointer()
            .focus_visible(focused)
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(about.clone()).build(window, cx)
            })
            .on_hover(cx.listener(|app, over, _, cx| {
                app.monitor.over = *over;
                cx.notify();
            }))
            .on_click(cx.listener(|app, _, window, cx| {
                app.act(WindowAction::ShowTasks(!app.monitor.open), window, cx)
            }))
            .children(fuse)
            .child(div().relative().flex_shrink_0().child(blocks).children(dot))
            .when(!small_header, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(says),
                )
            })
            .when(small_header && !idle, |el| el.child(div().flex_1()))
            .children(time)
            .children(count)
            .children(percent)
            .children(unknown)
            .children(check)
            .when(more > 0 && !small_header, |el| {
                el.child(small(format!("+{more}"), MUTED).text_size(px(12.)))
            })
    }
}

fn noise_step() -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| (now.as_millis() as u64 / FLICKER) as usize % 4096)
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    On,
    Held,
    /// Closed, with the time since then.
    Won(f32),
}

/// The border from the middle of the left side, clockwise.
fn rim(width: f32, height: f32) -> Vec<(f32, f32)> {
    use std::f32::consts::FRAC_PI_2;
    let (r, i) = (7., 1.);
    let (right, bottom) = (width - i, height - i);
    let corners = [
        (i + r, i + r),
        (right - r, i + r),
        (right - r, bottom - r),
        (i + r, bottom - r),
    ];
    let mut points = vec![(i, height / 2.)];
    for (n, (x, y)) in corners.into_iter().enumerate() {
        for step in 0..=8 {
            let angle = (n as f32 + 2. + step as f32 / 8.) * FRAC_PI_2;
            points.push((x + angle.cos() * r, y + angle.sin() * r));
        }
    }
    points.push((i, height / 2.));
    points
}

/// The first `part` of a line, and where it ends.
fn cut(points: &[(f32, f32)], part: f32) -> Vec<(f32, f32)> {
    let long = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
    let all: f32 = points.windows(2).map(|w| long(w[0], w[1])).sum();
    let mut left = all * part.clamp(0., 1.);
    let mut out = vec![points[0]];
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let step = long(a, b);
        if step >= left {
            let t = if step > 0. { left / step } else { 0. };
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            break;
        }
        left -= step;
        out.push(b);
    }
    out
}

fn ink([r, g, b]: [f32; 3], a: f32) -> gpui::Hsla {
    let [r, g, b] = [r, g, b].map(|v| v / 255.);
    gpui::Rgba { r, g, b, a }.into()
}

fn mix(from: [f32; 3], to: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|q| from[q] + (to[q] - from[q]) * t.clamp(0., 1.))
}

/// The border as a fuse that burns with the progress.
fn fuse(part: f32, line: Line, step: usize, still: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let (width, height) = (f32::from(area.size.width), f32::from(area.size.height));
            let closed = part >= 1.;
            let points = cut(&rim(width, height), part);
            let at =
                |(x, y): (f32, f32)| -> Point<gpui::Pixels> { area.origin + point(px(x), px(y)) };
            let color = match line {
                Line::On => ink(GOLD, 1.),
                Line::Held => ink([150., 150., 156.], 0.7),
                Line::Won(_) if still => ink(DONE, 1.),
                Line::Won(_) if !closed => ink(GOLD, 1.),
                Line::Won(ms) => ink(mix(PALE, DONE, (ms - 450.) / 300.), 1.),
            };
            let end = points[points.len() - 1];
            if part > 0. {
                let mut path = PathBuilder::stroke(px(2.));
                path.move_to(at(points[0]));
                points[1..].iter().for_each(|p| path.line_to(at(*p)));
                let built: Result<Path, _> = path.build();
                if let Ok(path) = built {
                    window.paint_path(path, color);
                }
            }
            if still {
                return;
            }
            let mut dot = |(x, y): (f32, f32), side: f32, color| {
                let corner = at((x.round(), y.round()));
                let side = size(px(side), px(side));
                window.paint_quad(fill(Bounds::new(corner, side), color));
            };
            let turn = std::f32::consts::TAU;
            if line == Line::On || matches!(line, Line::Won(_)) && !closed {
                dot((end.0 - 3., end.1 - 3.), 6., ink(GOLD, 0.45));
                dot((end.0 - 2., end.1 - 2.), 4., ink(PALE, 1.));
                for k in 0..4 {
                    let angle = noise(k, step, 1) * turn;
                    let far = 3. + noise(k, step, 2) * 5.;
                    let to = (end.0 + angle.cos() * far, end.1 + angle.sin() * far);
                    dot(to, 1., ink(GOLD, (1.15 - far / 9.).clamp(0., 1.)));
                }
            }
            if let Line::Won(ms) = line {
                let t = (ms - 330.) / BURST;
                if !(0. ..1.).contains(&t) {
                    return;
                }
                for k in 0..SPARKS {
                    let angle = (k as f32 + noise(k, 1, 7) * 0.8) / SPARKS as f32 * turn;
                    let far = 9. + (1. - (1. - t).powi(3)) * (12. + noise(k, 2, 7) * 26.);
                    let x = 20. + angle.cos() * far;
                    let y = height / 2. + angle.sin() * far * 0.6 + t * t * 10.;
                    let side = if k % 3 == 0 { 3. } else { 2. };
                    let color = if k % 2 == 0 { DONE } else { GOLD };
                    dot((x, y), side, ink(color, 1. - t));
                }
            }
        },
    )
    .absolute()
    .top(px(-1.))
    .left(px(-1.))
    .right(px(-1.))
    .bottom(px(-1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fuse_runs_once_around_the_button() {
        let points = rim(256., 36.);
        let long = |part: f32| {
            let line = cut(&points, part);
            let pairs = line.windows(2);
            pairs
                .map(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1))
                .sum::<f32>()
        };
        let all = long(1.);
        // The straight sides and four quarters of a circle.
        assert!((all - (2. * (240. + 20.) + 44.)).abs() < 1., "{all}");
        for part in [0., 0.1, 0.5, 0.99] {
            assert!((long(part) - all * part).abs() < 0.1);
        }
        let last = *cut(&points, 1.).last().unwrap();
        assert!((last.0 - 1.).abs() < 0.01 && (last.1 - 18.).abs() < 0.01);
    }
}
