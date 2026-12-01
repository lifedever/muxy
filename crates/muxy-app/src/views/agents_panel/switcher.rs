use std::cmp::Reverse;
use std::collections::HashMap;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{Animation, AnimationExt, pulsating_between};
use gpui::{
    AnyElement, AppContext, Context, FocusHandle, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, ParentElement, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, actions, div, px,
};
use muxy_app_core::{PaneId, ServerId};
use muxy_protocol::SessionId;
use muxy_ui::theme::{Elevation, Theme};
use muxy_ui::tr;

use super::palette;
use super::{status_color, status_name};
use crate::model::AppModel;
use crate::model::agents_panel::{AgentStatus, RunningAgent};
use crate::model::tab_windows::Surface;
use crate::views::overlays::{Mark, Overlay, OverlayView, Placement};

actions!(
    agent_switcher,
    [SwitchAgent, SwitchAgentBack, Choose, Cancel]
);

const CONTEXT: &str = "AgentSwitcher";
const REVEAL_DELAY: Duration = Duration::from_millis(100);
const CARD_WIDTH: f32 = 236.0;
const CARD_HEIGHT: f32 = 128.0;
const CARD_RADIUS: f32 = 12.0;
const PANEL_RADIUS: f32 = 22.0;
const ICON_TILE: f32 = 30.0;
const ICON: f32 = 18.0;
const PILL_HEIGHT: f32 = 20.0;
const DOT: f32 = 6.0;
const PILL_FILL: f32 = 0.16;
const BREATH: Duration = Duration::from_millis(1600);
const MAX_ROWS: usize = 3;

pub(crate) fn bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("ctrl-tab", SwitchAgent, Some("WorkspaceTabs")),
        KeyBinding::new("ctrl-shift-tab", SwitchAgentBack, Some("WorkspaceTabs")),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("ctrl-escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("enter", Choose, Some(CONTEXT)),
        KeyBinding::new("ctrl-enter", Choose, Some(CONTEXT)),
    ]
}

pub(crate) fn listen(handlers: gpui::Div, cx: &mut Context<AppModel>) -> gpui::Div {
    handlers
        .on_action(cx.listener(|model, _: &SwitchAgent, window, cx| {
            model.switch_agent(false, window, cx);
        }))
        .on_action(cx.listener(|model, _: &SwitchAgentBack, window, cx| {
            model.switch_agent(true, window, cx);
        }))
}

pub(crate) struct Switcher {
    entries: Vec<Entry>,
    selected: usize,
    shown: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _reveal: Task<()>,
    _titles: Task<()>,
    _activation: Subscription,
}

struct Entry {
    agent: RunningAgent,
    current: bool,
    title: SharedString,
    place: SharedString,
}

impl Switcher {
    fn step(&mut self, back: bool) {
        let count = self.entries.len();
        if count == 0 {
            return;
        }
        self.selected = if back {
            (self.selected + count - 1) % count
        } else {
            (self.selected + 1) % count
        };
        self.scroll.scroll_to_item(self.selected);
    }
}

pub(super) fn ranked(
    mut agents: Vec<RunningAgent>,
    recent: &[PaneId],
    focused: Option<PaneId>,
) -> Vec<(RunningAgent, bool)> {
    agents.retain(|agent| agent.hidden.is_none());
    let recency = |pane: PaneId| {
        recent
            .iter()
            .position(|candidate| *candidate == pane)
            .unwrap_or(usize::MAX)
    };
    agents.sort_by_key(|agent| {
        (
            Reverse(focused == Some(agent.pane)),
            recency(agent.pane),
            palette::attention(agent.status),
            Reverse(agent.finished_at),
            agent.order,
        )
    });
    agents
        .into_iter()
        .map(|agent| (agent, focused == Some(agent.pane)))
        .collect()
}

fn first_choice(count: usize, starts_on_current: bool, back: bool) -> usize {
    if count == 0 {
        return 0;
    }
    if back {
        return count - 1;
    }
    usize::from(starts_on_current && count > 1)
}

impl AppModel {
    fn switch_agent(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay::AgentSwitcher(switcher)) = &mut self.overlay {
            switcher.step(back);
            cx.notify();
            return;
        }
        if self.overlay.is_some()
            || self.dialogs.is_open()
            || self.surface_of(window) != Surface::Main
        {
            cx.propagate();
            return;
        }
        let recent: Vec<PaneId> = self.state.window().recent_panes().collect();
        let ranked = ranked(self.running_agents(), &recent, self.active_pane());
        if ranked.is_empty() {
            cx.propagate();
            return;
        }
        let none = HashMap::new();
        let entries: Vec<Entry> = ranked
            .into_iter()
            .map(|(agent, current)| Entry {
                agent,
                current,
                title: palette::label(&agent, &none, self).0.into(),
                place: self.switcher_place(&agent),
            })
            .collect();
        let starts_on_current = entries.first().is_some_and(|entry| entry.current);
        let selected = first_choice(entries.len(), starts_on_current, back);
        let agents: Vec<RunningAgent> = entries.iter().map(|entry| entry.agent).collect();
        let sessions = palette::claude_sessions(&agents);
        let titles = cx.spawn(async move |model, cx| {
            if sessions.is_empty() {
                return;
            }
            let prompts = cx
                .background_spawn(async move { palette::last_prompts(&sessions) })
                .await;
            let _ = model.update(cx, |model, cx| model.name_switcher_agents(&prompts, cx));
        });
        let reveal = cx.spawn_in(window, async move |model, cx| {
            cx.background_executor().timer(REVEAL_DELAY).await;
            let _ = model.update_in(cx, Self::reveal_switcher);
        });
        let activation = cx.observe_window_activation(window, |model, window, cx| {
            if !window.is_window_active() {
                model.cancel_switcher(window, cx);
            }
        });
        let focus = cx.focus_handle();
        self.focus_owner.place(&focus, window);
        self.open_overlay(
            Overlay::AgentSwitcher(Switcher {
                entries,
                selected,
                shown: false,
                focus,
                scroll: ScrollHandle::new(),
                _reveal: reveal,
                _titles: titles,
                _activation: activation,
            }),
            cx,
        );
        cx.notify();
    }

    fn name_switcher_agents(
        &mut self,
        prompts: &HashMap<SessionId, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(Overlay::AgentSwitcher(switcher)) = &self.overlay else {
            return;
        };
        let titles: Vec<String> = switcher
            .entries
            .iter()
            .map(|entry| palette::label(&entry.agent, prompts, self).0)
            .collect();
        if let Some(Overlay::AgentSwitcher(switcher)) = &mut self.overlay {
            for (entry, title) in switcher.entries.iter_mut().zip(titles) {
                entry.title = title.into();
            }
        }
        cx.notify();
    }

    fn switcher_place(&self, agent: &RunningAgent) -> SharedString {
        let location = self.agents_location(agent.project);
        if agent.server.is_local() {
            location.into()
        } else {
            format!("{location} · {}", self.server_label(agent.server)).into()
        }
    }

    fn reveal_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !control_held(window) {
            self.choose_agent(None, window, cx);
            return;
        }
        if let Some(Overlay::AgentSwitcher(switcher)) = &mut self.overlay {
            switcher.shown = true;
            cx.notify();
        }
    }

    fn choose_agent(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::AgentSwitcher(switcher)) = &self.overlay else {
            return;
        };
        let target = switcher
            .entries
            .get(index.unwrap_or(switcher.selected))
            .map(|entry| entry.agent);
        self.close_overlay(cx);
        if let Some(agent) = target {
            self.focus_agent(agent.project, agent.tab, agent.pane, cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn cancel_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.overlay, Some(Overlay::AgentSwitcher(_))) {
            return;
        }
        self.close_overlay(cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn select_switcher_agent(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(Overlay::AgentSwitcher(switcher)) = &mut self.overlay
            && switcher.selected != index
            && index < switcher.entries.len()
        {
            switcher.selected = index;
            cx.notify();
        }
    }
}

#[cfg(target_os = "macos")]
fn control_held(_: &Window) -> bool {
    muxy_ui::keyboard::held_modifiers().control
}

#[cfg(not(target_os = "macos"))]
fn control_held(window: &Window) -> bool {
    window.modifiers().control
}

impl OverlayView for Switcher {
    fn render(
        &self,
        mark: Option<Mark>,
        model: &AppModel,
        window: &Window,
        cx: &mut Context<AppModel>,
    ) -> AnyElement {
        let root = div()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_modifiers_changed(cx.listener(
                |model, event: &gpui::ModifiersChangedEvent, window, cx| {
                    if !event.modifiers.control {
                        model.choose_agent(None, window, cx);
                    }
                },
            ))
            .on_action(cx.listener(|model, _: &Choose, window, cx| {
                model.choose_agent(None, window, cx);
            }))
            .on_action(cx.listener(|model, _: &Cancel, window, cx| {
                model.cancel_switcher(window, cx);
            }));
        if !self.shown {
            return root.into_any_element();
        }
        root.absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|model, _, window, cx| {
                    model.cancel_switcher(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(self.panel(mark, model, window, cx))
            .into_any_element()
    }

    fn placement(&self, _: &AppModel) -> Placement {
        Placement::OwnBackdrop
    }

    fn marks_bounds(&self, _: &AppModel) -> bool {
        true
    }
}

impl Switcher {
    fn panel(
        &self,
        mark: Option<Mark>,
        model: &AppModel,
        window: &Window,
        cx: &mut Context<AppModel>,
    ) -> AnyElement {
        let m = model.metrics;
        let theme = &model.theme;
        let gap = m.spacing4();
        let padding = m.spacing5();
        let card = m.scaled(CARD_WIDTH);
        let room = window.viewport_size().width * 0.9 - padding * 2.0;
        let fits = ((room + gap) / (card + gap)).floor().max(1.0);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "The column count is a small positive whole number"
        )]
        let (columns, rows) = grid(self.entries.len(), fits as usize);
        let width = card * amount(columns) + gap * (amount(columns) - 1.0);
        let height = m.scaled(CARD_HEIGHT) * amount(rows) + gap * (amount(rows) - 1.0);
        let live: HashMap<(ServerId, SessionId), RunningAgent> = model
            .running_agents()
            .into_iter()
            .map(|agent| ((agent.server, agent.session), agent))
            .collect();
        div()
            .id("agent-switcher")
            .role(Role::Dialog)
            .aria_label(tr!("Agents"))
            .debug_selector(|| "agent-switcher".into())
            .relative()
            .p(padding)
            .rounded(m.scaled(PANEL_RADIUS))
            .border_1()
            .border_color(theme.border)
            .bg(theme.raised())
            .shadow(Elevation::Modal.shadow(theme.bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("agent-switcher-cards")
                    .track_scroll(&self.scroll)
                    .w(width)
                    .max_h(height)
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap(gap)
                    .children(self.entries.iter().enumerate().map(|(index, entry)| {
                        let agent = live
                            .get(&(entry.agent.server, entry.agent.session))
                            .copied()
                            .unwrap_or(entry.agent);
                        card_view(index, entry, &agent, index == self.selected, model, cx)
                    })),
            )
            .children(mark.map(|mark| mark.of(model)))
            .into_any_element()
    }
}

fn grid(count: usize, fits: usize) -> (usize, usize) {
    let count = count.max(1);
    let columns = count.div_ceil(count.div_ceil(fits.max(1)));
    (columns, count.div_ceil(columns).min(MAX_ROWS))
}

fn amount(count: usize) -> f32 {
    f32::from(u16::try_from(count).unwrap_or(u16::MAX))
}

fn card_view(
    index: usize,
    entry: &Entry,
    agent: &RunningAgent,
    selected: bool,
    model: &AppModel,
    cx: &mut Context<AppModel>,
) -> AnyElement {
    let m = model.metrics;
    let theme = &model.theme;
    let light = theme.bg.l >= 0.5;
    div()
        .id(("agent-switcher-card", index))
        .debug_selector(move || format!("agent-switcher-card-{index}"))
        .w(m.scaled(CARD_WIDTH))
        .h(m.scaled(CARD_HEIGHT))
        .flex()
        .flex_col()
        .gap(m.spacing4())
        .p(m.spacing6())
        .rounded(m.scaled(CARD_RADIUS))
        .when(selected, |card| {
            card.bg(theme.fg.opacity(if light { 0.08 } else { 0.12 }))
        })
        .on_mouse_move(cx.listener(move |model, _, _, cx| {
            model.select_switcher_agent(index, cx);
        }))
        .on_click(cx.listener(move |model, _, window, cx| {
            model.choose_agent(Some(index), window, cx);
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(m.spacing4())
                .child(
                    div()
                        .flex_none()
                        .size(m.scaled(ICON_TILE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(m.radius_lg())
                        .border_1()
                        .border_color(theme.fg.opacity(0.08))
                        .bg(theme.bg)
                        .child(super::super::tab_activity::provider_icon(
                            agent.provider,
                            m.scaled(ICON),
                            model,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(m.scaled(11.5))
                        .text_color(theme.fg_muted)
                        .truncate()
                        .child(entry.place.clone()),
                )
                .when(entry.current, |head| head.child(current_tag(model))),
        )
        .child(
            div()
                .flex_none()
                .text_size(m.scaled(13.5))
                .line_height(m.scaled(19.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if selected {
                    theme.fg
                } else {
                    theme.fg.opacity(0.8)
                })
                .line_clamp(2)
                .text_ellipsis()
                .child(entry.title.clone()),
        )
        .child(
            div()
                .mt_auto()
                .flex()
                .items_center()
                .justify_between()
                .gap(m.spacing4())
                .child(status_pill(index, agent, model))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(m.font_footnote())
                        .text_color(theme.fg_dim)
                        .truncate()
                        .child(agent.provider.name()),
                ),
        )
        .into_any_element()
}

fn current_tag(model: &AppModel) -> AnyElement {
    let m = model.metrics;
    div()
        .flex_none()
        .px(m.scaled(6.0))
        .py(m.scaled(1.0))
        .rounded(m.scaled(5.0))
        .bg(model.theme.fg.opacity(0.1))
        .text_size(m.font_caption())
        .font_weight(FontWeight::MEDIUM)
        .text_color(model.theme.fg_muted)
        .child(tr!("Current"))
        .into_any_element()
}

fn working_green(theme: &Theme) -> Hsla {
    if theme.bg.l >= 0.5 {
        gpui::rgb(0x24_8a_3d).into()
    } else {
        gpui::rgb(0x30_d1_58).into()
    }
}

fn status_pill(index: usize, agent: &RunningAgent, model: &AppModel) -> AnyElement {
    let m = model.metrics;
    let theme = &model.theme;
    let attention = status_color(agent.status, model);
    let (text, fill, glyph) = match agent.status {
        AgentStatus::Blocked | AgentStatus::Completed => (
            attention,
            attention.opacity(PILL_FILL),
            Some(
                div()
                    .size(m.scaled(DOT))
                    .rounded_full()
                    .bg(attention)
                    .into_any_element(),
            ),
        ),
        AgentStatus::Working => {
            let green = working_green(theme);
            let dot = div().size(m.scaled(DOT)).rounded_full().bg(green);
            let glyph = if model.quick.reduce_motion() {
                dot.into_any_element()
            } else {
                dot.with_animation(
                    ("agent-switcher-working", index),
                    Animation::new(BREATH)
                        .repeat()
                        .with_easing(pulsating_between(0.3, 1.0)),
                    Styled::opacity,
                )
                .into_any_element()
            };
            (green, green.opacity(PILL_FILL), Some(glyph))
        }
        AgentStatus::Idle => (theme.fg_dim, theme.fg.opacity(0.07), None),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(m.scaled(5.0))
        .h(m.scaled(PILL_HEIGHT))
        .pl(m.scaled(if glyph.is_some() { 7.0 } else { 8.0 }))
        .pr(m.scaled(8.0))
        .rounded_full()
        .bg(fill)
        .text_color(text)
        .text_size(m.font_footnote())
        .line_height(m.scaled(PILL_HEIGHT))
        .font_weight(FontWeight::MEDIUM)
        .children(glyph)
        .child(status_name(agent.status))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::agents_panel::{AgentStatus, HiddenTab};
    use muxy_app_core::{ProjectId, ServerId, TabId};
    use muxy_protocol::AgentProvider;

    fn agent(pane: PaneId, session: u64, status: AgentStatus) -> RunningAgent {
        RunningAgent {
            server: ServerId::local(),
            session: SessionId::new(session).expect("session"),
            project: ProjectId::new(),
            tab: TabId::new(),
            pane,
            provider: AgentProvider::Claude,
            status,
            finished_at: None,
            hidden: None,
            order: (0, 0),
        }
    }

    fn panes(ranked: &[(RunningAgent, bool)]) -> Vec<PaneId> {
        ranked.iter().map(|(agent, _)| agent.pane).collect()
    }

    #[test]
    fn agents_follow_the_order_their_panes_were_last_used() {
        let pane: [PaneId; 5] = std::array::from_fn(|_| PaneId::new());
        let agents = vec![
            agent(pane[0], 1, AgentStatus::Idle),
            agent(pane[1], 2, AgentStatus::Blocked),
            agent(pane[2], 3, AgentStatus::Working),
            agent(pane[3], 4, AgentStatus::Idle),
            agent(pane[4], 5, AgentStatus::Blocked),
        ];
        let recent = [pane[2], pane[0], pane[1]];
        let ranked = ranked(agents, &recent, Some(pane[2]));
        assert_eq!(
            panes(&ranked),
            [pane[2], pane[0], pane[1], pane[4], pane[3]],
            "agents never focused come last, the one needing input first"
        );
        assert_eq!(
            ranked
                .iter()
                .map(|(_, current)| *current)
                .collect::<Vec<_>>(),
            [true, false, false, false, false]
        );
    }

    #[test]
    fn the_focused_agent_leads_even_before_history_records_it() {
        let pane: [PaneId; 2] = std::array::from_fn(|_| PaneId::new());
        let agents = vec![
            agent(pane[0], 1, AgentStatus::Idle),
            agent(pane[1], 2, AgentStatus::Idle),
        ];
        let ranked = ranked(agents, &[pane[0], pane[1]], Some(pane[1]));
        assert_eq!(panes(&ranked), [pane[1], pane[0]]);
    }

    #[test]
    fn background_agent_tabs_are_left_out() {
        let pane: [PaneId; 2] = std::array::from_fn(|_| PaneId::new());
        let mut hidden = agent(pane[1], 2, AgentStatus::Blocked);
        hidden.hidden = Some(HiddenTab { key: 7 });
        let ranked = ranked(
            vec![agent(pane[0], 1, AgentStatus::Idle), hidden],
            &[],
            None,
        );
        assert_eq!(panes(&ranked), [pane[0]]);
    }

    #[test]
    fn agents_stay_on_one_row_while_it_fits_and_wrap_into_even_rows() {
        assert_eq!(grid(6, 6), (6, 1));
        assert_eq!(grid(4, 7), (4, 1));
        assert_eq!(grid(6, 5), (3, 2));
        assert_eq!(grid(7, 5), (4, 2));
        assert_eq!(grid(30, 4), (4, 3), "more rows than fit scroll");
        assert_eq!(grid(3, 0), (1, 3));
    }

    #[test]
    fn a_tap_lands_on_the_previous_agent_and_shift_on_the_last() {
        assert_eq!(first_choice(3, true, false), 1);
        assert_eq!(first_choice(3, false, false), 0);
        assert_eq!(first_choice(1, true, false), 0);
        assert_eq!(first_choice(3, true, true), 2);
        assert_eq!(first_choice(0, false, false), 0);
    }
}
