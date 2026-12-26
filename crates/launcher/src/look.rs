//! Colors, type, motion and controls that every screen shares.
use crate::actions;
use gpui::{
    Animation, AnimationExt, App, Bounds, BoxShadow, DismissEvent, Div, ElementId, Entity,
    EventEmitter, Focusable, FontWeight, Hsla, Pixels, SharedString, Size, Stateful,
    StyleRefinement, Window, canvas, div, prelude::*, px, relative, rgb,
};
use gpui_component::{
    Disableable, Theme, ThemeMode,
    animation::{Lerp, cubic_bezier},
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    input::Input,
    menu::PopupMenu,
    popover::Popover,
    tooltip::Tooltip,
    v_flex,
};
use launcher_platform::motion;
use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

pub(super) const BG: u32 = 0x0a0a0b;
pub(super) const PANEL: u32 = 0x161618;
pub(super) const RAISED: u32 = 0x1c1c1f;
const FLOATING: u32 = 0x222225;
pub(super) const LINE: u32 = 0x232324;
pub(super) const TEXT: u32 = 0xf5f5f7;
pub(super) const SOFT: u32 = 0xd2d2d7;
pub(super) const MUTED: u32 = 0xa1a1a6;
pub(super) const FAINT: u32 = 0x929297;
pub(super) const TORCH: u32 = 0xffc24b;
const ON_TORCH: u32 = 0x14110a;
pub(super) const ERROR: u32 = 0xff9a8f;
pub(super) const WARN: u32 = 0xeac489;
pub(super) const GOOD: u32 = 0x93d3a2;
pub(super) const GOLD: [f32; 3] = [255., 194., 75.];
pub(super) const ERROR_INK: [f32; 3] = [255., 159., 146.];
/// How long a progress takes to reach its new value, in milliseconds.
const GLIDE: f32 = 330.;

pub(super) const DISPLAY: &str = "Inter Display";
const FONTS: [&[u8]; 5] = [
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
    include_bytes!("../fonts/InterDisplay-SemiBold.ttf"),
    include_bytes!("../fonts/GeistMono-Regular.ttf"),
];

pub(super) fn white(part: f32) -> Hsla {
    gpui::white().opacity(part)
}

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

pub(super) fn apply(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let fonts = FONTS.map(Cow::Borrowed).to_vec();
    let loaded = cx.text_system().add_fonts(fonts).is_ok();
    Theme::update(cx, |theme| {
        let (text, mono) = match loaded {
            true => ("Inter", "Geist Mono"),
            false => ("Segoe UI", "Consolas"),
        };
        theme.font_family = text.into();
        theme.mono_font_family = mono.into();
        theme.font_size = px(16.);
        theme.radius = px(8.);
        theme.radius_lg = px(14.);
        theme.background = color(BG);
        theme.foreground = color(TEXT);
        theme.border = white(0.1);
        theme.input = white(0.15);
        theme.ring = color(TORCH);
        theme.caret = color(TORCH);
        theme.selection = color(TORCH).opacity(0.3);
        theme.muted = white(0.07);
        theme.muted_foreground = color(FAINT);
        theme.popover = color(FLOATING).opacity(0.96);
        theme.popover_foreground = color(TEXT);
        theme.accent = white(0.1);
        theme.accent_foreground = color(TEXT);
        theme.secondary = white(0.045);
        theme.secondary_hover = white(0.1);
        theme.secondary_active = white(0.14);
        theme.secondary_foreground = color(TEXT);
        theme.button = white(0.045);
        theme.button_hover = white(0.1);
        theme.button_active = white(0.14);
        theme.button_foreground = color(TEXT);
        theme.primary = color(TORCH);
        theme.primary_hover = color(0xffcb66);
        theme.primary_active = color(0xdba63f);
        theme.primary_foreground = color(ON_TORCH);
        theme.button_primary = color(TORCH);
        theme.button_primary_hover = color(0xffcb66);
        theme.button_primary_active = color(0xdba63f);
        theme.button_primary_foreground = color(ON_TORCH);
        theme.danger = color(ERROR);
    });
    follow_motion(cx);
}

/// Movement stays on when Windows does not answer.
pub(super) fn follow_motion(cx: &mut App) {
    cx.set_reduce_motion(motion::reduced().unwrap_or(false));
}

/// Follows the setting of Windows while `window` is open.
pub(super) fn watch_motion(window: &Window, cx: &App) {
    let Some(handle) = actions::handle(window) else {
        return;
    };
    // Windows calls in the middle of its own message, so the answer waits.
    let (tx, rx) = async_channel::unbounded();
    motion::follow(handle, move || {
        let _ = tx.try_send(());
    });
    cx.spawn(async move |cx| {
        while rx.recv().await.is_ok() {
            cx.update(follow_motion);
        }
    })
    .detach();
}

/// The curve of every movement, from 0 to 1.
pub(super) fn eased(part: f32) -> f32 {
    curve()(part)
}

fn curve() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.32, 0.72, 0., 1.)
}

struct Moving<T> {
    from: T,
    to: T,
    since: Instant,
}

/// A part that grows to `target` at a steady pace, and whether it is still moving. The caller asks
/// for the next frame.
pub(super) fn glide(
    id: impl Into<ElementId>,
    target: f32,
    window: &mut Window,
    cx: &mut App,
) -> (f32, bool) {
    let now = Instant::now();
    let state = window.use_keyed_state(id, cx, |_, _| Moving {
        from: target,
        to: target,
        since: now,
    });
    let still = cx.reduce_motion();
    state.update(cx, |state, _| {
        let part = ((now - state.since).as_secs_f32() * 1000. / GLIDE).min(1.);
        let value = state.from + (state.to - state.from) * part;
        if still || target < value {
            (state.from, state.to) = (target, target);
        } else if state.to != target {
            *state = Moving {
                from: value,
                to: target,
                since: now,
            };
        } else {
            return (value, part < 1. && state.from != state.to);
        }
        (state.from, state.from != state.to)
    })
}

/// The value on its way to `target`, which takes `ms` from wherever it is now.
pub(super) fn transition<T: Lerp + Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    target: T,
    ms: u64,
    window: &mut Window,
    cx: &mut App,
) -> T {
    let now = Instant::now();
    let state = window.use_keyed_state(id, cx, |_, _| Moving {
        from: target.clone(),
        to: target.clone(),
        since: now,
    });
    let still = cx.reduce_motion();
    let (value, moving) = state.update(cx, |state, _| {
        let part = (now - state.since).as_secs_f32() * 1000. / ms as f32;
        let value = match part < 1. {
            true => state.from.lerp(&state.to, curve()(part)),
            false => state.to.clone(),
        };
        if still {
            state.from = target.clone();
            state.to = target.clone();
            return (target, false);
        }
        if state.to != target {
            state.from = value.clone();
            state.to = target;
            state.since = now;
            return (value, true);
        }
        (value, part < 1. && state.from != state.to)
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

/// Appears once from `from` pixels above or below, while it fades in.
pub(super) fn enter(
    id: impl Into<ElementId>,
    ms: u64,
    from: f32,
    content: impl IntoElement,
) -> impl IntoElement {
    let animation = Animation::new(Duration::from_millis(ms)).with_easing(curve());
    let holder = div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .child(content);
    holder.with_animation(id, animation, move |el, t| {
        el.opacity(t).top(px(from * (1. - t)))
    })
}

/// The size of the parent that holds the returned element, known one frame after it first shows.
pub(super) fn measured(
    id: ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (Option<Size<f32>>, impl IntoElement + use<>) {
    let state = window.use_keyed_state(id, cx, |_, _| None);
    let known = *state.read(cx);
    let measure = move |area: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
        let now = Some(area.size.map(f32::from));
        if now != known {
            cx.defer(move |cx| {
                state.update(cx, |state, cx| {
                    *state = now;
                    cx.notify();
                });
            });
        }
    };
    let gauge = canvas(measure, |_, _, _, _| ()).absolute().inset_0();
    (known, gauge)
}

/// Whether the pointer is over the element that uses the returned listener.
pub(super) fn hovered(
    id: ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (bool, impl Fn(&bool, &mut Window, &mut App) + use<>) {
    let state = window.use_keyed_state(id, cx, |_, _| false);
    let now = *state.read(cx);
    let follow = move |over: &bool, _: &mut Window, cx: &mut App| {
        state.update(cx, |state, cx| {
            *state = *over;
            cx.notify();
        });
    };
    (now, follow)
}

fn part(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(id.clone().into(), name.into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The answer that matters now.
    Main,
    Quiet,
    Danger,
    /// Without a border.
    Plain,
}

/// A button whose colors change in 200 ms.
pub(super) fn button(
    id: impl Into<ElementId>,
    kind: Kind,
    off: bool,
    window: &mut Window,
    cx: &mut App,
) -> Button {
    let id = id.into();
    let state = window.use_keyed_state(part(&id, "over"), cx, |_, _| false);
    if off && *state.read(cx) {
        state.update(cx, |over, _| *over = false);
    }
    let hovered = *state.read(cx);
    let (rest, hover, pressed, border, text) = match kind {
        Kind::Main => (
            color(TORCH),
            color(0xffcb66),
            color(0xdba63f),
            gpui::transparent_black(),
            color(ON_TORCH),
        ),
        Kind::Quiet | Kind::Danger => {
            let text = if kind == Kind::Danger { ERROR } else { TEXT };
            (
                white(0.045),
                white(0.1),
                white(0.03),
                white(0.15),
                color(text),
            )
        }
        Kind::Plain => (
            white(0.),
            white(0.08),
            white(0.04),
            gpui::transparent_black(),
            color(SOFT),
        ),
    };
    let target = if hovered { hover } else { rest };
    let now = transition(part(&id, "color"), target, 200, window, cx);
    let colors = ButtonCustomVariant::new(cx)
        .color(border)
        .foreground(text)
        .hover(now)
        .active(pressed);
    Button::new(id)
        .custom(colors)
        .disabled(off)
        .on_hover(move |over, _, cx| {
            state.update(cx, |state, cx| {
                *state = *over;
                cx.notify();
            })
        })
        .h(px(34.))
        .px(px(13.))
        .border_1()
        .border_color(border)
        .bg(now)
        .text_color(text)
        .font_weight(FontWeight::MEDIUM)
        .when(off, |button| button.opacity(0.45))
}

/// A field of 36 pixels that lights up under the pointer.
pub(super) fn field(
    id: impl Into<ElementId>,
    input: Input,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    field_of(36., id, input, window, cx)
}

pub(super) fn field_of(
    height: f32,
    id: impl Into<ElementId>,
    input: Input,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let state = window.use_keyed_state(part(&id, "over"), cx, |_, _| false);
    let target = if *state.read(cx) { 0.075 } else { 0.045 };
    let now = transition(part(&id, "color"), target, 200, window, cx);
    div()
        .id(id)
        .on_hover(move |over, _, cx| {
            state.update(cx, |state, cx| {
                *state = *over;
                cx.notify();
            })
        })
        .child(Styled::h(input, px(height)).bg(white(now)))
}

/// One choice among a few. The mark slides to the chosen one.
pub(super) fn segments(
    id: &'static str,
    options: impl IntoIterator<Item = Button>,
    chosen: usize,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let options: Vec<_> = options.into_iter().collect();
    let part = 1. / options.len().max(1) as f32;
    let at = transition(id, chosen as f32 * part, 320, window, cx);
    div()
        .w(px(360.))
        .h(px(36.))
        .p(px(3.))
        .rounded(px(8.))
        .bg(white(0.07))
        .child(
            div()
                .relative()
                .size_full()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(at))
                        .w(relative(part))
                        .rounded(px(6.))
                        .bg(rgb(0x2c2c30))
                        .border_1()
                        .border_color(white(0.15)),
                )
                .child(h_flex().size_full().children(options)),
        )
}

pub(super) fn segment(
    id: impl Into<ElementId>,
    label: &'static str,
    chosen: bool,
    window: &mut Window,
    cx: &mut App,
) -> Button {
    choice(id, chosen, window, cx).label(label)
}

/// One of the `segments`, without what it says.
pub(super) fn choice(
    id: impl Into<ElementId>,
    chosen: bool,
    window: &mut Window,
    cx: &mut App,
) -> Button {
    let text = color(if chosen { TEXT } else { MUTED });
    let id = id.into();
    let text = transition(part(&id, "text"), text, 200, window, cx);
    let none = gpui::transparent_black();
    let colors = ButtonCustomVariant::new(cx).foreground(text).color(none);
    Button::new(id)
        .custom(colors)
        .toggled(chosen)
        .flex_1()
        .min_w_0()
        .h_full()
        .px_1()
        .border_1()
        .border_color(none)
        .rounded(px(6.))
        .text_color(text)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
}

pub(super) fn badge(text: impl Into<SharedString>, ink: u32) -> Div {
    h_flex()
        .h(px(22.))
        .px_2()
        .flex_shrink_0()
        .rounded(px(6.))
        .border_1()
        .border_color(white(0.15))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(ink))
        .child(text.into())
}

/// The ring of the focus around an own control.
pub(super) fn focused(style: StyleRefinement) -> StyleRefinement {
    let ring = BoxShadow::new(px(0.), px(0.), color(TORCH).opacity(0.35)).spread_radius(px(3.));
    style.border_color(rgb(TORCH)).shadow(vec![ring])
}

/// A menu that enters like the questions.
pub(super) fn dropdown(
    id: &'static str,
    trigger: Button,
    items: impl Fn(PopupMenu) -> PopupMenu + 'static,
) -> Popover {
    popup(id, trigger, move |window, cx| {
        PopupMenu::build(window, cx, |menu, _, _| items(menu))
    })
}

/// Opens what `build` makes, with the focus in it, until it dismisses itself.
pub(super) fn popup<V: Focusable + Render + EventEmitter<DismissEvent>>(
    id: &'static str,
    trigger: Button,
    build: impl Fn(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Popover {
    let popover = SharedString::from(format!("menu-{id}"));
    Popover::new(popover.clone())
        .appearance(false)
        .overlay_closable(false)
        .trigger(trigger)
        .content(move |_, window, cx| {
            let slot = window.use_keyed_state(popover.clone(), cx, |_, _| None::<Entity<V>>);
            let open = slot.read(cx).clone();
            let menu = open.unwrap_or_else(|| {
                let menu = build(window, cx);
                menu.focus_handle(cx).focus(window, cx);
                let owner = cx.entity().downgrade();
                let gone = slot.downgrade();
                window
                    .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
                        let _ = owner.update(cx, |popover, cx| popover.dismiss(window, cx));
                        let _ = gone.update(cx, |menu, _| *menu = None);
                    })
                    .detach();
                slot.update(cx, |slot, _| *slot = Some(menu.clone()));
                menu
            });
            enter("menu-enter", 280, -8., menu)
        })
}

/// Whether the pointer is over a `card`.
pub(super) fn over(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> bool {
    let state = window.use_keyed_state(part(&id.into(), "over"), cx, |_, _| false);
    *state.read(cx)
}

/// A card that lights up under the pointer when it can be opened.
pub(super) fn card(
    id: impl Into<ElementId>,
    opens: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let lit = opens && over(id.clone(), window, cx);
    lit_card(id, opens, lit, window, cx)
}

pub(super) fn lit_card(
    id: impl Into<ElementId>,
    opens: bool,
    lit: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let state = window.use_keyed_state(part(&id, "over"), cx, |_, _| false);
    let (fill, line) = match lit {
        true => (color(RAISED), white(0.2)),
        false => (color(PANEL), white(0.1)),
    };
    let fill = transition(part(&id, "color"), fill, 300, window, cx);
    let line = transition(part(&id, "line"), line, 300, window, cx);
    div()
        .id(id)
        .on_hover(move |over, _, cx| {
            state.update(cx, |state, cx| {
                *state = *over;
                cx.notify();
            })
        })
        .rounded(px(14.))
        .border_1()
        .border_color(line)
        .bg(fill)
        .when(opens, |el| el.cursor_pointer().focus_visible(focused))
}

/// Rows with a line between them.
pub(super) fn panel(rows: impl IntoIterator<Item = Div>) -> Div {
    noted_panel(None, rows)
}

/// The same, with what matters to every row above them.
pub(super) fn noted_panel(
    notes: impl IntoIterator<Item = Div>,
    rows: impl IntoIterator<Item = Div>,
) -> Div {
    let rows = rows.into_iter().enumerate();
    v_flex()
        .rounded(px(14.))
        .border_1()
        .border_color(white(0.1))
        .bg(rgb(PANEL))
        .py_1()
        .children(notes)
        .children(rows.map(|(i, row)| {
            row.mx_5()
                .py(px(18.))
                .when(i > 0, |row| row.border_t_1().border_color(white(0.07)))
        }))
}

/// What a row is about on the left, and its controls on the right or below.
pub(super) fn row(about: impl IntoElement, hint: impl Into<SharedString>, controls: Div) -> Div {
    let hint = hint.into();
    v_flex().child(
        h_flex()
            .flex_wrap()
            .gap_x_6()
            .gap_y(px(10.))
            .child(
                v_flex()
                    .flex_1()
                    .flex_basis(px(240.))
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(about))
                    .when(!hint.is_empty(), |el| el.child(muted(hint))),
            )
            .child(controls),
    )
}

/// Shows the chosen one and opens the others.
pub(super) fn select(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    ink: u32,
    off: bool,
    window: &mut Window,
    cx: &mut App,
) -> Button {
    let label = div().flex_1().min_w_0().truncate().child(label.into());
    let label = label.text_color(rgb(ink));
    let arrow = crate::home::icon("\u{e70d}").text_size(px(10.));
    button(id, Kind::Quiet, off, window, cx)
        .w_full()
        .h(px(36.))
        .font_weight(FontWeight::NORMAL)
        .child(h_flex().w_full().gap_2().child(label).child(arrow))
}

/// The frame of a screen: its title and what comes below, in a column of at most `width`.
pub(super) fn page(width: f32, title: &'static str, hint: Option<&'static str>) -> Div {
    v_flex()
        .w_full()
        .max_w(px(width))
        .mx_auto()
        .px_6()
        .pt_8()
        .pb(px(96.))
        .child(
            div()
                .text_size(px(28.))
                .line_height(px(36.))
                .font_family(DISPLAY)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .children(hint.map(|hint| div().mt_1().text_color(rgb(MUTED)).child(hint)))
}

/// Says what a control does. The buttons above already follow the pointer, so they cannot.
pub(super) fn tip(id: &'static str, text: String, control: Button) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        .child(control)
}

/// A small button with only a picture.
pub(super) fn tool(
    id: impl Into<ElementId>,
    glyph: &'static str,
    about: String,
    window: &mut Window,
    cx: &mut App,
) -> Button {
    button(id, Kind::Plain, false, window, cx)
        .size(px(30.))
        .px_0()
        .flex_shrink_0()
        .accessibility_label(about)
        .child(crate::home::icon(glyph).text_size(px(12.)))
}

/// Above everything else, on a panel almost opaque.
pub(super) fn floating(content: Div) -> Div {
    let drop = BoxShadow::new(px(0.), px(24.), gpui::black().opacity(0.5)).blur_radius(px(60.));
    content
        .bg(color(FLOATING).opacity(0.96))
        .border_1()
        .border_color(white(0.09))
        .shadow(vec![drop])
        .rounded(px(14.))
}

pub(super) fn small(text: impl Into<SharedString>, ink: u32) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(ink))
        .child(text.into())
}

pub(super) fn muted(text: impl Into<SharedString>) -> Div {
    small(text, MUTED)
}

pub(super) fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(22.))
        .line_height(px(28.))
        .font_family(DISPLAY)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}
