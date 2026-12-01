use crate::{PaneId, WindowState};

impl WindowState {
    pub fn recent_panes(&self) -> impl Iterator<Item = PaneId> + '_ {
        self.focus_history.iter().rev().copied()
    }
}
