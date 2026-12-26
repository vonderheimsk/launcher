//! The bar with every instance, at the left of every screen.
use super::*;
use gpui::{Div, Role, Stateful};
use gpui_component::tooltip::Tooltip;

const WIDTH: f32 = 68.;
/// Below this window, the screens need the space.
const LEAST: f32 = 800.;
/// Up to this many instances, the library shows all of them at once.
pub(super) const FEW: usize = 3;

impl Launcher {
    pub(super) fn sided(&self, window: &Window) -> bool {
        let wide = f32::from(window.viewport_size().width) >= LEAST;
        wide && self.ready() && self.items.len() > FEW
    }

    /// The width that the bar leaves to the screens.
    pub(super) fn room(&self, window: &Window) -> f32 {
        let side = if self.sided(window) { WIDTH } else { 0. };
        f32::from(window.viewport_size().width) - side
    }

    /// The instance that has its screen open.
    pub(super) fn open_instance(&self) -> Option<i64> {
        let form = self.form.as_ref();
        let form = form.filter(|_| self.at_home() && !self.versions.open)?;
        form.item.as_ref().map(|item| item.id)
    }

    pub(super) fn side_bar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.sided(window) {
            return None;
        }
        let ids = self.shelf_order();
        let blocks = ids.into_iter().filter_map(|id| self.item(id));
        let blocks: Vec<_> = blocks
            .map(|item| self.side_block(&item, window, cx))
            .collect();
        let bar = v_flex()
            .id("side-bar")
            .role(Role::Navigation)
            .aria_label(i18n::INSTANCES)
            .h_full()
            .w(px(WIDTH))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .py_4()
            .bg(rgb(BG))
            .border_r_1()
            .border_color(white(0.09))
            .overflow_y_scroll()
            .track_scroll(&self.shelf.side)
            .children(blocks);
        Some(bar)
    }

    fn side_block(
        &self,
        item: &Instance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let number = id as usize;
        let open = self.open_instance() == Some(id);
        let play = self.active_play(id);
        let state = play.map(|play| match play.progress {
            Progress::Running => (i18n::IN_GAME, GOOD),
            _ => match self.hold(play.task) {
                Some(held) => (held, MUTED),
                None => (i18n::PREPARING, TORCH),
            },
        });
        let (version, family) = (&item.config.minecraft, item.config.family());
        let about = i18n::open_instance(&item.name, version, family);
        let (about, name) = match state {
            Some((state, _)) => (
                format!("{about}, {state}"),
                format!("{} · {state}", item.name),
            ),
            None => (about, item.name.clone()),
        };
        let reach = ("side-reach", number).into();
        let (focus, _, reveal) = self.reach(reach, true, &self.shelf.side, window, cx);
        let (over, follow) = hovered(("side", number).into(), window, cx);
        let fill = match (open, over) {
            (true, _) => 0.12,
            (_, true) => 0.07,
            _ => 0.,
        };
        let fill = transition(("side-fill", number), fill, 200, window, cx);
        let mark = open.then(|| {
            let mark = div().absolute().left(px(-12.)).top(px(12.));
            mark.w(px(3.)).h(px(20.)).rounded_r(px(2.)).bg(rgb(TORCH))
        });
        let state = state.map(|(_, ink)| {
            let dot = div().absolute().right(px(1.)).bottom(px(1.));
            dot.size(px(12.))
                .rounded_full()
                .border_2()
                .border_color(rgb(BG))
                .bg(rgb(ink))
        });
        div()
            .id(("side", number))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(px(44.))
            .flex_shrink_0()
            .rounded(px(10.))
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(white(fill))
            .cursor_pointer()
            .focus_visible(focused)
            .track_focus(&focus)
            .role(Role::Button)
            .aria_label(about)
            .aria_selected(open)
            .on_hover(follow)
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            .on_click(cx.listener(move |app, _, window, cx| {
                if app.open_instance() != Some(id) {
                    // The island flies only from its own card.
                    app.page = instance::Page::Other;
                    app.act(WindowAction::OpenDraft(Some(id)), window, cx);
                }
            }))
            .child(self.block(Some(id), 32., window, cx))
            .children(mark)
            .children(state)
            .children(reveal)
    }
}
