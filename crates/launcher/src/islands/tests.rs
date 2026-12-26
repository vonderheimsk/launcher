use super::*;
use std::sync::OnceLock;

/// Pixels for each texel, as if the screen had another scaling.
pub fn texel() -> Option<usize> {
    static K: OnceLock<Option<usize>> = OnceLock::new();
    *K.get_or_init(|| std::env::var("ISLANDS_TEXEL").ok()?.parse().ok())
}

impl Islands {
    /// The islands that take part in each step.
    pub fn moving(&self) -> usize {
        self.clock.as_ref().map_or(0, |_| self.visible().len())
    }

    pub fn ready(&self) -> usize {
        self.shown.len()
    }

    /// Another window hides them, so nothing moves.
    pub fn covered(&self) -> bool {
        self.window.is_some_and(covered)
    }

    pub fn grounds(&self) -> usize {
        self.grounds.len()
    }

    /// The phases of the assembly that an instance reached, and those of the whole island.
    pub fn built(&self, id: i64) -> Option<(usize, usize)> {
        let top = self.shown.get(&Spot::Top(Some(id)));
        let shown = top.or_else(|| self.shown.get(&Spot::Card(id)))?;
        Some((shown.goal, shown.ground.goal(1000)))
    }

    /// As if a client had arrived.
    pub fn color(&mut self, cx: &mut Context<Self>) {
        let mut art = Art::dark();
        art.dark = false;
        self.art = Some(Arc::new(art));
        cx.notify();
    }
}

impl Islands {
    /// Where the island on its way lands, and whether it left yet.
    pub fn flight(&self) -> Option<(Spot, bool)> {
        self.flight
            .as_ref()
            .map(|flight| (flight.to, flight.started()))
    }

    pub fn shows(&self, spot: Spot) -> bool {
        self.shown.contains_key(&spot)
    }
}
