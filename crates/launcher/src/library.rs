//! The library: the last instance on top, the others as cards or a list, and what shows
//! while there is nothing to list.
use super::*;
use crate::{
    bar::{self, CELL, SMALL, Tone, bar},
    home::icon,
    islands::{Glow, Spot},
    side::FEW,
};
use gpui::{Corners, Div, ElementId, Focusable, Pixels, Role, ScrollHandle, Size, Stateful, point};
use launcher_core::{
    library::Lost,
    runs::{Runs, now},
    tasks::Work,
};
use std::{cmp::Reverse, time::Instant};

gpui::actions!(launcher, [FindInstance]);

/// The widest page, with its margins.
const WIDEST: f32 = 1360.;
const MARGIN: f32 = 24.;
const HEADER: f32 = 56.;
/// Above the panel, and between it and the title below.
const TOP: f32 = 16.;
const BELOW: f32 = 44.;
const GAP: f32 = 20.;
const CARD: f32 = 330.;
/// Below this window, the list leaves out the account and the total.
const NARROW: f32 = 1000.;
/// A fast start shows no wait.
const PATIENCE: Duration = Duration::from_millis(300);
const RISE: f32 = 320.;

pub(super) struct Shelf {
    /// The instance of the top panel.
    front: Option<i64>,
    scroll: ScrollHandle,
    /// Of the bar at the left.
    pub side: ScrollHandle,
    finding: bool,
    /// From where the page rises to the search field.
    rising: Option<(f32, Instant)>,
    pub since: Instant,
    pub reload: FocusHandle,
    pub create: FocusHandle,
}

impl Shelf {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        Self {
            front: None,
            scroll: ScrollHandle::new(),
            side: ScrollHandle::new(),
            finding: false,
            rising: None,
            since: Instant::now(),
            reload: cx.focus_handle().tab_stop(true),
            create: cx.focus_handle().tab_stop(true),
        }
    }

    #[cfg(test)]
    pub fn rewind(&mut self) {
        self.rising = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    #[cfg(test)]
    pub fn down(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    pub fn shows(&self, id: Option<i64>) -> bool {
        self.front == id
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Span {
    Top,
    /// The top row of an instance.
    Studio,
    Card,
    Row,
}

fn words(text: &str) -> Vec<String> {
    let words = text.split_whitespace();
    words.map(str::to_lowercase).collect()
}

/// Every word is part of the name, the version, the loader or the account.
fn matches(item: &Instance, words: &[String]) -> bool {
    let fields = [
        &item.name,
        &item.config.minecraft,
        item.config.family(),
        &item.player,
    ];
    let fields = fields.map(|field| field.to_lowercase());
    let found = |word: &String| fields.iter().any(|field| field.contains(word));
    words.iter().all(found)
}

/// The last one played first, then the newest of those never played.
fn order(id: i64, runs: &Runs) -> impl Ord + use<> {
    (Reverse(runs.last_played()), Reverse(id))
}

fn title(text: &'static str) -> Div {
    div()
        .text_size(px(28.))
        .line_height(px(36.))
        .font_family(DISPLAY)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// The largest text of a page, for the width of its window.
fn large(text: String, window: &Window) -> Div {
    let size = f32::from(window.viewport_size().width) * 0.04;
    let size = size.clamp(34., 52.);
    div()
        .w_full()
        .text_size(px(size))
        .line_height(px((size * 1.08).ceil()))
        .font_family(DISPLAY)
        .font_weight(FontWeight::SEMIBOLD)
        .line_clamp(2)
        .child(text)
}

/// Beside a large button.
fn big(button: Button) -> Button {
    button
        .h(px(46.))
        .px(px(18.))
        .rounded(px(10.))
        .text_size(px(16.))
}

/// A column of the list: a fixed width, or a share of what is left with a smallest one.
#[derive(Clone, Copy)]
enum Column {
    Fixed(f32),
    Share(f32, f32),
}

fn cell(column: Column) -> Div {
    let cell = div().truncate();
    match column {
        Column::Fixed(width) => cell.w(px(width)).flex_shrink_0(),
        Column::Share(share, least) => cell.flex_grow(share).flex_basis(px(0.)).min_w(px(least)),
    }
}

/// Block, name, version, loader, account, last played, total and `Play`.
fn columns(narrow: bool) -> [Option<Column>; 8] {
    use Column::{Fixed, Share};
    match narrow {
        true => [
            Some(Fixed(32.)),
            Some(Share(1.4, 120.)),
            Some(Fixed(70.)),
            Some(Fixed(78.)),
            None,
            Some(Share(1.1, 110.)),
            None,
            Some(Fixed(84.)),
        ],
        false => [
            Some(Fixed(32.)),
            Some(Share(1.6, 140.)),
            Some(Fixed(84.)),
            Some(Fixed(92.)),
            Some(Share(0.8, 80.)),
            Some(Share(1., 120.)),
            Some(Fixed(64.)),
            Some(Fixed(84.)),
        ],
    }
}

fn high(window: &Window) -> f32 {
    (f32::from(window.viewport_size().height) * 0.5)
        .clamp(300., 400.)
        .round()
}

impl Launcher {
    fn wide(&self, window: &Window) -> f32 {
        self.room(window).min(WIDEST) - MARGIN * 2.
    }

    /// The library is what the window shows, whether it opened or not.
    pub(super) fn shelved(&self) -> bool {
        self.at_home() && self.form.is_none()
    }

    /// Follows the instance selected in the library. Pressing `Play` on a card selects it, but the
    /// card stays where it is until its game closes or the library is opened again.
    pub(super) fn settle_front(&mut self) {
        let first = self.items.first().map(|item| item.id);
        let kept = self.shelf.front.filter(|id| self.item(*id).is_some());
        let playing = first.is_some_and(|id| self.in_use(id));
        let waits = kept.is_some() && self.shelved() && playing;
        self.shelf.front = if waits { kept } else { first };
    }

    fn words(&self, cx: &gpui::App) -> Vec<String> {
        words(&self.search.read(cx).value())
    }

    fn findable(&self, cx: &gpui::App) -> bool {
        self.ready()
            && !self.items.is_empty()
            && (self.items.len() > FEW || self.list_view || !self.words(cx).is_empty())
    }

    /// Those below the top panel, or everything that the search finds.
    fn listed(&self, words: &[String]) -> Vec<&Instance> {
        let front = self.shelf.front;
        let items = self.items.iter().filter(|item| match words {
            [] => Some(item.id) != front,
            _ => matches(item, words),
        });
        let mut items: Vec<_> = items.collect();
        items.sort_by_cached_key(|item| {
            let runs = self.client.runs(item.id).unwrap_or_default();
            (Some(item.id) != front, order(item.id, &runs))
        });
        items
    }

    /// It has a card now, in view or not.
    pub(super) fn carded(&self, id: i64, cx: &gpui::App) -> bool {
        let words = self.words(cx);
        !self.list_view && self.item(id).is_some_and(|item| matches(&item, &words))
    }

    #[cfg(test)]
    pub(super) fn shown_order(&self, cx: &gpui::App) -> Vec<i64> {
        match &self.words(cx)[..] {
            [] => self.shelf_order(),
            words => self.listed(words).iter().map(|item| item.id).collect(),
        }
    }

    /// The one on top, and then the others as without a search.
    pub(super) fn shelf_order(&self) -> Vec<i64> {
        let others = self.listed(&[]).into_iter().map(|item| item.id);
        self.shelf.front.into_iter().chain(others).collect()
    }

    pub(super) fn open_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.words(cx);
        let first = self.listed(&words).first().map(|item| item.id);
        if let Some(id) = first.filter(|_| !words.is_empty() && self.shelved()) {
            self.act(WindowAction::OpenDraft(Some(id)), window, cx);
        }
    }

    pub(super) fn find_instance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asks = self.closing.is_some()
            || self.asks_to_leave()
            || self.accounts.asking()
            || self.asks()
            || self.deleting.is_some();
        if asks || !self.shelved() || !self.findable(cx) {
            return;
        }
        self.search.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.rise();
        cx.notify();
    }

    /// `Esc` clears the search, and then leaves its field. False anywhere else.
    pub(super) fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focused = self.search.focus_handle(cx).is_focused(window);
        if !self.shelved() || !focused {
            return false;
        }
        if self.search.read(cx).value().is_empty() {
            self.focus.focus(window, cx);
        } else {
            self.act(WindowAction::FilterLibrary(String::new()), window, cx);
        }
        true
    }

    fn rise(&mut self) {
        let from = -f32::from(self.shelf.scroll.offset().y);
        self.shelf.rising = Some((from, Instant::now()));
    }

    /// Before each picture. A search that starts brings its field to the top.
    pub(super) fn follow_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let finding = self.shelved() && self.ready() && !self.words(cx).is_empty();
        if finding && !self.shelf.finding {
            self.rise();
        }
        self.shelf.finding = finding;
        let Some((from, since)) = self.shelf.rising else {
            return;
        };
        let part = since.elapsed().as_secs_f32() * 1000. / RISE;
        let part = if cx.reduce_motion() { 1. } else { part.min(1.) };
        let to = high(window) + BELOW;
        let now = from + (to - from) * eased(part);
        self.shelf.scroll.set_offset(point(px(0.), px(-now)));
        match part < 1. {
            true => window.request_animation_frame(),
            false => self.shelf.rising = None,
        }
    }

    pub(super) fn arrange(&mut self, by: &Client, layout: Layout, cx: &mut Context<Self>) -> Done {
        if !self.ready() {
            return Err(Refusal::Unavailable);
        }
        self.list_view = layout == Layout::List;
        if self.client.layout() == Some(layout) {
            return Ok(());
        }
        let lost = |app: &mut Self, reason: &str| app.fail(i18n::layout_lost(reason));
        match by.keep_layout(layout) {
            Err(refusal) => lost(self, refusal.message()),
            Ok(pending) => cx
                .spawn(async move |this, cx| {
                    if let Err(stop) = pending.reply.await {
                        let _ = this.update(cx, |app, cx| {
                            lost(app, &stop.message());
                            cx.notify();
                        });
                    }
                })
                .detach(),
        }
        Ok(())
    }

    pub(super) fn open_library_folder(&mut self, by: &Client, cx: &mut Context<Self>) -> Done {
        if !matches!(self.library, LibraryState::Failed(..)) {
            return Err(Refusal::Unavailable);
        }
        let pending = by.open_library_folder()?;
        cx.spawn(async move |this, cx| {
            if let Err(stop) = pending.reply.await {
                let _ = this.update(cx, |app, cx| {
                    app.fail(stop.message());
                    cx.notify();
                });
            }
        })
        .detach();
        Ok(())
    }

    /// `Play`, the blocks of a preparation, or the game that is open.
    pub(super) fn play_control(
        &self,
        item: &Instance,
        span: Span,
        lit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let play = self.active_play(id);
        let off = play.is_some() || !item.config.playable() || self.unsaved(id, cx);
        let kind = match !off && (lit || matches!(span, Span::Top | Span::Studio)) {
            true => Kind::Main,
            false => Kind::Quiet,
        };
        let (name, width, cell) = match span {
            Span::Top => ("play-top", 152., CELL),
            Span::Studio => ("play-studio", 88., SMALL),
            Span::Card => ("play-card", 84., SMALL),
            Span::Row => ("play-row", 84., SMALL),
        };
        let held = play.and_then(|play| self.hold(play.task));
        let running = play.is_some_and(|play| play.progress == Progress::Running);
        let says = match play {
            None => i18n::PLAY,
            Some(_) if running => i18n::IN_GAME,
            Some(_) => held.unwrap_or(i18n::PREPARING),
        };
        let blocks = (play.is_some() && !running).then(|| {
            let mut tasks = self.monitor.tasks.iter().rev();
            let share = tasks.find_map(|task| {
                let of = matches!(&task.work, Work::Prepare { instance, .. } if *instance == id);
                task.share.filter(|_| of && task.state.active())
            });
            let part = share.map_or(0., |share| f32::from(share.thousandths) / 1000.);
            let (part, moving) = glide((name, id as usize), part, window, cx);
            if moving {
                self.monitor.beat(33);
            }
            let side = self.loader.read(cx).side(self.style(id));
            let tone = if held.is_some() { Tone::Held } else { Tone::On };
            let blocks = bar(side, part, tone, cx.reduce_motion(), cell);
            div().w(px(bar::width(8, cell))).child(blocks)
        });
        let launch = item.clone();
        let press = button((name, id as usize), kind, off, window, cx)
            .w(px(width))
            .px_0()
            .accessibility_label(i18n::control(says, &item.name))
            .map(|button| match blocks {
                Some(blocks) => button.child(blocks),
                None if running => button.child(says).text_color(rgb(TORCH)),
                None => button
                    .when(span != Span::Row, |button| {
                        button.child(icon("\u{f5b0}").text_size(px(12.)))
                    })
                    .child(says),
            })
            .when(play.is_some(), |button| button.opacity(1.))
            .on_click(cx.listener(move |app, _, window, cx| {
                let client = app.client.clone();
                let _ = app.start(&client, &launch, cx);
                app.focus_question(window, cx);
            }));
        let press = match span {
            Span::Top => big(press).px_0(),
            Span::Studio => press.h(px(30.)),
            _ => press,
        };
        // A click on a disabled Play must not open the instance.
        div()
            .id("play-area")
            .flex_shrink_0()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(press)
    }

    /// For a part of the page that the keyboard reaches: its focus, whether the keyboard is there,
    /// and what brings it into view.
    pub(super) fn reach(
        &self,
        id: ElementId,
        stop: bool,
        scroll: &ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (FocusHandle, bool, Option<impl IntoElement + use<>>) {
        let make = |_: &mut Window, cx: &mut Context<(FocusHandle, bool)>| {
            (cx.focus_handle().tab_stop(stop), false)
        };
        let state = window.use_keyed_state(id, cx, make);
        let focus = state.read(cx).0.clone();
        let inside = focus.contains_focused(window, cx) && window.last_input_was_keyboard();
        let was = state.update(cx, |state, _| std::mem::replace(&mut state.1, inside));
        let scroll = scroll.clone();
        let show = move |area: Bounds<Pixels>, (), window: &mut Window, cx: &mut gpui::App| {
            let (view, edge) = (scroll.bounds(), px(16.));
            let above = view.top() + edge - area.top();
            let under = area.bottom() + edge - view.bottom();
            let by = match above > px(0.) {
                true => above,
                // Never past its own top.
                false => above.max(-under.max(px(0.))),
            };
            if by != px(0.) {
                scroll.set_offset(scroll.offset() + point(px(0.), by));
                window.defer(cx, |window, _| window.refresh());
            }
        };
        let show = gpui::canvas(|_, _, _| (), show).absolute().inset_0();
        (focus, inside, (inside && !was).then_some(show))
    }

    /// Opens the instance, by mouse or keyboard.
    fn opens(&self, el: Stateful<Div>, item: &Instance, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = item.id;
        el.role(Role::Button)
            .aria_label(i18n::open_instance(
                &item.name,
                &item.config.minecraft,
                item.config.family(),
            ))
            .cursor_pointer()
            .on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::OpenDraft(Some(id)), w, cx)),
            )
    }

    fn sky(
        &self,
        place: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = window.use_keyed_state("sky", cx, |_, _| (place, place, Instant::now()));
        let (from, since) = state.update(cx, |state, _| {
            if state.1 != place {
                *state = (state.1, place, Instant::now());
            }
            (state.0, state.2)
        });
        let part = since.elapsed().as_secs_f32() / 0.6;
        let part = if cx.reduce_motion() || from == place {
            1.
        } else {
            part.min(1.)
        };
        if part < 1. {
            window.request_animation_frame();
        }
        let mut light = |place, part| {
            self.islands.update(cx, |islands, cx| {
                islands.light(Glow::Page, place, part, Corners::default(), cx)
            })
        };
        let old = (part < 1.).then(|| light(from, 1. - part));
        let new = light(place, part);
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(-HEADER))
            .h(px(640.))
            .children(old)
            .child(new)
    }

    /// The panel of the large island, with its light and its floor.
    fn stage(
        &self,
        panel: Stateful<Div>,
        (spot, style): (Spot, islands::Style),
        area: Size<f32>,
        lift: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let place = style.place.filter(|_| style.on);
        let room = gpui::size((area.width * 0.56).floor(), area.height);
        let (light, island) = self.islands.update(cx, |islands, cx| {
            let corners = Corners::all(px(13.));
            let light = islands.light(Glow::Stage, place, 1., corners, cx);
            (light, islands.show(spot, style, room, lift, window, cx))
        });
        let right = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(room.width))
            .children(island);
        panel
            .relative()
            .overflow_hidden()
            .h(px(area.height))
            .child(light)
            .child(right)
    }

    fn front_panel(
        &self,
        item: &Instance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = ("front", item.id as usize);
        let area = gpui::size(self.wide(window), high(window));
        let lit = over(id, window, cx) || self.in_use(item.id);
        let lift = transition(("front-lift", item.id as usize), lift(lit), 400, window, cx);
        let (focus, _, reveal) =
            self.reach("front-reach".into(), true, &self.shelf.scroll, window, cx);
        let panel = lit_card(id, true, lit, window, cx).track_focus(&focus);
        let panel = self.opens(panel, item, cx);
        let spot = Spot::Top(Some(item.id));
        let style = self.style(item.id);
        let panel = self.stage(panel, (spot, style), area, lift, window, cx);
        let badges = [
            item.config.minecraft.clone(),
            item.config.family().into(),
            item.player.clone(),
        ];
        let line = match item.config.playable() {
            true => self.played(item.id),
            false => i18n::NOT_SUPPORTED.into(),
        };
        let ink = if item.config.playable() { MUTED } else { WARN };
        let text = v_flex()
            .absolute()
            .left(px(40.))
            .top_0()
            .bottom_0()
            .w(px((area.width * 0.44 - 24.).floor()))
            .justify_center()
            .items_start()
            .child(large(item.name.clone(), window))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .mt(px(14.))
                    .mb(px(8.))
                    .children(badges.map(|text| badge(text, SOFT).max_w_full().truncate())),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .text_color(rgb(ink))
                    .child(line),
            )
            .child(
                self.play_control(item, Span::Top, true, window, cx)
                    .mt(px(26.)),
            );
        panel.child(text).children(reveal).flex_shrink_0()
    }

    /// One card, with its island over the padding.
    fn shelf_card(
        &self,
        item: &Instance,
        area: Size<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let number = item.id as usize;
        let id = ("card", number);
        let (focus, keyboard, reveal) = self.reach(
            ("card-reach", number).into(),
            true,
            &self.shelf.scroll,
            window,
            cx,
        );
        let under = over(id, window, cx) || keyboard;
        let lit = under || self.in_use(item.id);
        let rise = transition(("card-lift", number), lift(under), 400, window, cx);
        let glow = transition(("card-glow", number), lift(lit), 400, window, cx);
        let style = self.style(item.id);
        let place = style.place.filter(|_| style.on);
        let room = gpui::size(area.width - 2., area.height);
        let (light, island) = self.islands.update(cx, |islands, cx| {
            let corners = Corners {
                top_left: px(13.),
                top_right: px(13.),
                ..Corners::default()
            };
            let light = islands.light(Glow::Card, place, 0.55 + 0.45 * glow, corners, cx);
            let spot = Spot::Card(item.id);
            (light, islands.show(spot, style, room, rise, window, cx))
        });
        let island = island.unwrap_or_else(|| self.block(Some(item.id), 48., window, cx));
        let (line, ink) = self.last_line(item, true);
        let about = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(px(17.))
                    .line_height(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.name.clone()),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .mt(px(6.))
                    .mb(px(6.))
                    .child(badge(item.config.minecraft.clone(), SOFT))
                    .child(badge(item.config.family().to_string(), SOFT)),
            )
            .child(small(line, ink).truncate());
        let card = lit_card(id, true, lit, window, cx);
        self.opens(card.track_focus(&focus), item, cx)
            .relative()
            .children(reveal)
            .flex()
            .flex_col()
            .w(px(area.width))
            .child(
                h_flex()
                    .relative()
                    .justify_center()
                    .h(px(area.height))
                    .child(light)
                    .child(island),
            )
            .child(
                h_flex()
                    .gap_3()
                    .px_5()
                    .pt(px(6.))
                    .pb_5()
                    .child(about)
                    .child(self.play_control(item, Span::Card, lit, window, cx)),
            )
    }

    /// The last card creates an instance.
    fn slot(
        &self,
        area: Size<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (focus, _, reveal) =
            self.reach("new-reach".into(), true, &self.shelf.scroll, window, cx);
        card("new-card", true, window, cx)
            .track_focus(&focus)
            .relative()
            .children(reveal)
            .role(Role::Button)
            .aria_label(i18n::NEW_INSTANCE)
            .on_click(cx.listener(|app, _, w, cx| app.act(WindowAction::OpenDraft(None), w, cx)))
            .flex()
            .flex_col()
            .w(px(area.width))
            .child(
                h_flex().justify_center().h(px(area.height)).child(
                    h_flex()
                        .size(px(64.))
                        .rounded_full()
                        .justify_center()
                        .bg(white(0.07))
                        .text_color(rgb(SOFT))
                        .child(icon("\u{e710}").text_size(px(20.))),
                ),
            )
            .child(
                v_flex()
                    .px_5()
                    .pt(px(6.))
                    .pb_5()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(i18n::NEW_INSTANCE),
                    )
                    .child(muted(i18n::NEW_INSTANCE_HINT)),
            )
    }

    /// When it was last played, or why it cannot be.
    fn last_line(&self, item: &Instance, card: bool) -> (String, u32) {
        if !item.config.playable() {
            return (i18n::NOT_SUPPORTED.into(), WARN);
        }
        let play = self.active_play(item.id);
        if play.is_some_and(|play| play.progress == Progress::Running) {
            return (i18n::IN_GAME.into(), MUTED);
        }
        let runs = self.client.runs(item.id).unwrap_or_default();
        let line = match runs.last_played().map(|last| i18n::ago(now() - last)) {
            None => i18n::NEVER_PLAYED.into(),
            Some(ago) if card => i18n::played_ago(&ago),
            Some(ago) => i18n::sentence(&ago),
        };
        (line, MUTED)
    }

    fn shelf_row(
        &self,
        item: &Instance,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = ("row", item.id as usize);
        let (under, follow) = hovered(id.into(), window, cx);
        let runs = self.client.runs(item.id).unwrap_or_default();
        let total = runs
            .last_played()
            .map(|_| i18n::total(runs.total_seconds()));
        let (last, ink) = self.last_line(item, false);
        let texts = [
            None,
            Some(item.name.clone()),
            Some(item.config.minecraft.clone()),
            Some(item.config.family().into()),
            Some(item.player.clone()),
            Some(last),
            Some(total.unwrap_or_default()),
        ];
        let fill = if under { 1. } else { 0. };
        let fill = transition(("row-fill", item.id as usize), fill, 200, window, cx);
        let columns = columns(narrow);
        let cells = columns.into_iter().zip(texts).enumerate();
        let cells = cells.filter_map(|(at, (column, text))| {
            let (cell, text) = (cell(column?), text?);
            Some(
                match at {
                    1 => cell
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(TEXT)),
                    5 => cell.text_color(rgb(ink)),
                    6 => cell.text_right(),
                    _ => cell,
                }
                .child(text),
            )
        });
        let cells: Vec<_> = cells.collect();
        let reach = ("row-reach", item.id as usize);
        let (focus, keyboard, reveal) =
            self.reach(reach.into(), true, &self.shelf.scroll, window, cx);
        let row = div().id(id).on_hover(follow).track_focus(&focus);
        let play = self.play_control(item, Span::Row, under || keyboard, window, cx);
        self.opens(row, item, cx)
            .relative()
            .children(reveal)
            .flex()
            .items_center()
            .h(px(56.))
            .px(px(15.))
            .gap(px(if narrow { 12. } else { 16. }))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|row| row.border_color(rgb(TORCH)))
            .rounded(px(12.))
            .bg(white(0.03 * fill))
            .child(self.block(Some(item.id), 32., window, cx))
            .children(cells)
            .child(play)
    }

    fn shelf_list(
        &self,
        items: &[&Instance],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let narrow = f32::from(window.viewport_size().width) < NARROW;
        let names = columns(narrow).into_iter().zip(i18n::LIBRARY_COLUMNS);
        let names = names.enumerate().filter_map(|(at, (column, name))| {
            let cell = cell(column?).child(name);
            Some(if at == 6 { cell.text_right() } else { cell })
        });
        let head = h_flex()
            .h(px(36.))
            .px_4()
            .gap(px(if narrow { 12. } else { 16. }))
            .text_size(px(12.))
            .text_color(rgb(FAINT))
            .children(names);
        let rows = items.iter().map(|item| {
            let row = self.shelf_row(item, narrow, window, cx);
            div()
                .border_t_1()
                .border_color(white(0.07))
                .child(row)
                .into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        v_flex()
            .rounded(px(14.))
            .border_1()
            .border_color(white(0.1))
            .bg(rgb(PANEL))
            .overflow_hidden()
            .text_size(px(13.))
            .text_color(rgb(MUTED))
            .child(head)
            .children(rows)
    }

    /// The title, how many there are, the search and the view.
    fn shelf_head(
        &self,
        shown: usize,
        finding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let all = self.items.len();
        let count = match finding {
            true => i18n::found(shown, all),
            false => all.to_string(),
        };
        let narrow = f32::from(window.viewport_size().width) < NARROW;
        let tools = self.findable(cx).then(|| {
            let clear = finding.then(|| {
                tool(
                    "clear-search",
                    "\u{e711}",
                    i18n::CLEAR_SEARCH.into(),
                    window,
                    cx,
                )
                .on_click(cx.listener(|app, _, w, cx| {
                    app.act(WindowAction::FilterLibrary(String::new()), w, cx);
                    app.search.update(cx, |input, cx| input.focus(w, cx));
                }))
            });
            let glass = icon("\u{e721}").text_size(px(13.)).text_color(rgb(MUTED));
            let input = Input::new(&self.search)
                .aria_label(i18n::FIND_INSTANCE)
                .prefix(glass)
                .when_some(clear, |input, clear| input.suffix(clear));
            let input = field("find", input, window, cx);
            let views = [
                (Layout::Grid, "\u{e80a}", i18n::GRID),
                (Layout::List, "\u{e8fd}", i18n::LIST),
            ];
            let views = views.map(|(layout, glyph, about)| {
                let chosen = self.list_view == (layout == Layout::List);
                choice(layout.id(), chosen, window, cx)
                    .accessibility_label(about)
                    .child(icon(glyph).text_size(px(14.)))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.act(WindowAction::ArrangeLibrary(layout), w, cx)
                    }))
            });
            let at = usize::from(self.list_view);
            let views = segments("view", views, at, window, cx);
            h_flex()
                .flex_1()
                .min_w_0()
                .justify_end()
                .gap(px(10.))
                .child(input.w(px(260.)).min_w(px(130.)))
                .child(views.w(px(78.)).flex_shrink_0())
        });
        let new = (all > FEW).then(|| {
            button("add", Kind::Quiet, false, window, cx)
                .h(px(36.))
                .accessibility_label(i18n::NEW_INSTANCE)
                .child(icon("\u{e710}").text_size(px(12.)))
                .when(!narrow, |button| button.child(i18n::NEW_INSTANCE))
                .on_click(
                    cx.listener(|app, _, w, cx| app.act(WindowAction::OpenDraft(None), w, cx)),
                )
        });
        let (focus, _, reveal) =
            self.reach("head-reach".into(), false, &self.shelf.scroll, window, cx);
        h_flex()
            .id("shelf-head")
            .track_focus(&focus)
            .relative()
            .children(reveal)
            .gap(px(10.))
            .mb(px(18.))
            .child(title(i18n::LIBRARY))
            .child(
                div()
                    .pt(px(3.))
                    .flex_shrink_0()
                    .text_color(rgb(FAINT))
                    .child(count),
            )
            .map(|head| match tools {
                Some(tools) => head.child(tools),
                None => head.child(div().flex_1()),
            })
            .children(new)
    }

    pub(super) fn library_screen(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let words = self.words(cx);
        let finding = !words.is_empty();
        let items = self.listed(&words);
        let front = self.shelf.front.and_then(|id| self.item(id));
        let (least, tall) = islands::least(window);
        let few = self.items.len() <= FEW;
        // Alone, the slot keeps the width of a card.
        let cells = items.len() + 1;
        let fits = (self.wide(window) + GAP) / (CARD.max(least + 2.) + GAP);
        let fits = (fits as usize).max(1);
        let count = if finding || items.is_empty() {
            fits
        } else {
            fits.min(cells)
        };
        let width = ((self.wide(window) + GAP) / count as f32).floor() - GAP;
        let area = gpui::size(width, (if few { 264. } else { 212_f32 }).max(tall).ceil());
        let none = finding && items.is_empty();
        let body = if none {
            self.nothing_found(window, cx).into_any_element()
        } else if self.list_view {
            match items.is_empty() {
                true => div().into_any_element(),
                false => self.shelf_list(&items, window, cx).into_any_element(),
            }
        } else {
            let cards = items.iter().map(|item| {
                let card = self.shelf_card(item, area, window, cx);
                card.into_any_element()
            });
            let cards: Vec<_> = cards.collect();
            let slot = (!finding).then(|| self.slot(area, window, cx));
            let grid = div().flex().flex_wrap().gap(px(GAP));
            grid.children(cards).children(slot).into_any_element()
        };
        let head = self.shelf_head(items.len(), finding, window, cx);
        let shelf = v_flex()
            .when(finding, |shelf| {
                shelf.min_h(px(f32::from(window.viewport_size().height) - 160.))
            })
            .child(head)
            .child(body);
        let style = front.as_ref().map(|item| self.style(item.id));
        let place = style.filter(|style| style.on).and_then(|style| style.place);
        let sky = self.sky(place, window, cx);
        let front = front.map(|item| self.front_panel(&item, window, cx));
        let page = v_flex()
            .w_full()
            .max_w(px(WIDEST))
            .mx_auto()
            .px(px(MARGIN))
            .pt(px(TOP))
            .pb(px(88.))
            .children(front)
            .child(shelf.mt(px(BELOW)).flex_shrink_0());
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(sky)
            .child(
                div()
                    .id("library")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.shelf.scroll)
                    .child(page),
            )
    }

    fn nothing_found(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let text = self.search.read(cx).value().trim().to_string();
        let clear = button("clear-none", Kind::Quiet, false, window, cx)
            .label(i18n::CLEAR_SEARCH)
            .on_click(cx.listener(|app, _, w, cx| {
                app.act(WindowAction::FilterLibrary(String::new()), w, cx);
                app.search.update(cx, |input, cx| input.focus(w, cx));
            }));
        v_flex()
            .px_6()
            .py(px(72.))
            .items_center()
            .text_center()
            .child(
                div()
                    .max_w_full()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::none_found(&text)),
            )
            .child(
                div()
                    .mt_1()
                    .mb(px(18.))
                    .text_color(rgb(MUTED))
                    .child(i18n::NONE_FOUND_HINT),
            )
            .child(clear)
    }

    /// The first account, and then the first instance.
    pub(super) fn welcome(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let style = islands::Style {
            place: Some(Place::Lake),
            on: true,
            built: 0,
            live: false,
        };
        let tall = f32::from(window.viewport_size().height) - HEADER - TOP - MARGIN;
        let area = gpui::size(self.wide(window), tall.clamp(300., 720.));
        let panel = lit_card("welcome", false, false, window, cx);
        let panel = self.stage(panel, (Spot::Top(None), style), area, 0., window, cx);
        let first = self.no_account();
        let (name, hint) = match first {
            true => (i18n::ADD_YOUR_ACCOUNT, i18n::ADD_YOUR_ACCOUNT_HINT),
            false => (i18n::CREATE_AN_INSTANCE, i18n::CREATE_AN_INSTANCE_HINT),
        };
        let step = match first {
            true => self.first_account(window, cx).into_any_element(),
            false => big(button("first-instance", Kind::Main, false, window, cx))
                .track_focus(&self.shelf.create)
                .child(icon("\u{e710}").text_size(px(13.)))
                .child(i18n::NEW_INSTANCE)
                .on_click(
                    cx.listener(|app, _, w, cx| app.act(WindowAction::OpenDraft(None), w, cx)),
                )
                .into_any_element(),
        };
        let text = v_flex()
            .w_full()
            .items_start()
            .child(large(name.into(), window))
            .child(
                div()
                    .w_full()
                    .mt(px(14.))
                    .mb(px(26.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .text_color(rgb(MUTED))
                    .child(hint),
            )
            .child(step);
        let text = div()
            .absolute()
            .left(px(40.))
            .top_0()
            .bottom_0()
            .w(px((area.width * 0.42).floor()))
            .flex()
            .items_center()
            .child(div().w_full().child(enter(
                ("welcome-step", usize::from(first)),
                360,
                10.,
                text,
            )));
        let sky = self.sky(style.place, window, cx);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(sky)
            .child(
                div()
                    .id("welcome-page")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(WIDEST))
                            .mx_auto()
                            .px(px(MARGIN))
                            .pt(px(TOP))
                            .pb(px(MARGIN))
                            .child(panel.child(text).flex_shrink_0()),
                    ),
            )
    }

    /// Why the library is not here yet.
    pub(super) fn library_status(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let body = v_flex().flex_1().min_h_0().items_center().justify_center();
        let LibraryState::Failed(why, reason) = &self.library else {
            let waited = self.shelf.since.elapsed();
            if let Some(left) = PATIENCE.checked_sub(waited) {
                self.monitor.beat(left.as_millis() as u64 + 1);
                return body;
            }
            return body
                .gap(px(14.))
                .text_color(rgb(MUTED))
                .child(self.loader.clone())
                .child(i18n::LOADING_LIBRARY);
        };
        let (name, text) = match why {
            Lost::Busy => (i18n::LIBRARY_USED, i18n::LIBRARY_USED_HINT.into()),
            Lost::Newer => (i18n::LIBRARY_NEWER, i18n::LIBRARY_NEWER_HINT.into()),
            Lost::Damaged => (i18n::LIBRARY_FAILED, i18n::LIBRARY_DAMAGED.into()),
            Lost::Other => (i18n::LIBRARY_FAILED, reason.clone()),
        };
        let reload = big(button("library-reload", Kind::Main, false, window, cx))
            .track_focus(&self.shelf.reload)
            .label(i18n::RELOAD)
            .on_click(cx.listener(|app, _, window, cx| {
                let client = app.client.clone();
                let _ = app.load_library(&client, window, cx);
            }));
        let folder = button("library-folder", Kind::Quiet, false, window, cx)
            .h(px(46.))
            .label(i18n::OPEN_LIBRARY_FOLDER)
            .on_click(cx.listener(|app, _, w, cx| app.act(WindowAction::OpenLibraryFolder, w, cx)));
        let notice = v_flex()
            .id("library-lost")
            .role(Role::Alert)
            .w(px(480.))
            .max_w_full()
            .items_start()
            .child(title(name))
            .child(div().mt_2().w_full().text_color(rgb(SOFT)).child(text))
            .child(
                div()
                    .mt_2()
                    .w_full()
                    .text_color(rgb(MUTED))
                    .child(i18n::LIBRARY_KEPT),
            )
            .child(
                h_flex()
                    .mt_6()
                    .flex_wrap()
                    .gap_2()
                    .child(reload)
                    .child(folder),
            );
        body.px(px(MARGIN)).child(notice)
    }
}

fn lift(up: bool) -> f32 {
    f32::from(u8::from(up))
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::{
        config::Loader,
        runs::{End, Run},
    };

    #[test]
    fn every_word_is_found_in_some_field() {
        let mut item = Instance::validated(1, "Cherry Village", "Alex_01").unwrap();
        item.config.minecraft = "1.21.1".into();
        let found = |item: &Instance, text| matches(item, &words(text));
        for text in [
            "",
            "  ",
            "cherry",
            "VILL cherry",
            "1.21",
            "vanilla alex",
            "ge  21",
        ] {
            assert!(found(&item, text), "{text}");
        }
        for text in ["neoforge", "cherry fabric", "1.20", "cherryvillage"] {
            assert!(!found(&item, text), "{text}");
        }
        item.config.loader = Some(Loader {
            family: "NeoForge".into(),
            build: "21.1.172".into(),
        });
        assert!(found(&item, "neo cherry") && !found(&item, "vanilla"));
        assert!(!found(&item, "172"));
    }

    #[test]
    fn the_last_one_played_comes_first() {
        let run = |ended, end| Run {
            id: 1,
            instance: 1,
            started: 0,
            ended,
            seconds: 5,
            end,
        };
        let none = Runs::default();
        let old = Runs(vec![run(10, Some(End::Closed))]);
        // An open game does not count yet.
        let new = Runs(vec![run(20, Some(End::Closed)), run(90, None)]);
        let mut all = [(1, &none), (2, &old), (3, &none), (4, &new)];
        all.sort_by_key(|(id, runs)| order(*id, runs));
        assert_eq!(all.map(|(id, _)| id), [4, 2, 3, 1]);
    }

    #[test]
    fn the_list_keeps_the_same_cells_in_a_small_window() {
        let shown = |narrow| columns(narrow).iter().flatten().count();
        assert_eq!((shown(false), shown(true)), (8, 6));
    }
}
