mod claude;

use std::cmp::Reverse;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::SharedString;
use muxy_protocol::{AgentProvider, SessionId};
use muxy_ui::command_palette::{Command, Registry};
use muxy_ui::picker::PickerLeading;

use super::status_name;
use crate::model::AppModel;
use crate::model::agents_panel::{AgentStatus, RunningAgent};
use crate::views::command_palette::Handler;

pub(crate) fn register(registry: &mut Registry<Handler>, model: &AppModel) {
    let focused = model
        .active_pane()
        .and_then(|pane| model.state.pane_session(pane));
    let is_focused = |agent: &RunningAgent| focused == Some((agent.server, agent.session));
    let mut agents = model.running_agents();
    agents.sort_by_key(|agent| {
        (
            is_focused(agent),
            attention(agent.status),
            Reverse(agent.finished_at),
        )
    });
    let prompts = last_prompts(&claude_sessions(&agents));
    for agent in &agents {
        registry.register(command(agent, &prompts, model).current(is_focused(agent)));
    }
}

pub(super) fn claude_sessions(agents: &[RunningAgent]) -> Vec<SessionId> {
    agents
        .iter()
        .filter(|agent| agent.server.is_local() && agent.provider == AgentProvider::Claude)
        .map(|agent| agent.session)
        .collect()
}

pub(super) fn last_prompts(sessions: &[SessionId]) -> HashMap<SessionId, String> {
    std::env::home_dir()
        .map(|home| claude::last_prompts(&home, sessions))
        .unwrap_or_default()
}

pub(super) fn attention(status: AgentStatus) -> u8 {
    match status {
        AgentStatus::Blocked => 0,
        AgentStatus::Completed => 1,
        AgentStatus::Working => 2,
        AgentStatus::Idle => 3,
    }
}

pub(super) fn label(
    agent: &RunningAgent,
    prompts: &HashMap<SessionId, String>,
    model: &AppModel,
) -> (String, String) {
    let project = model.state.project(agent.project);
    let provider = agent.provider.name();
    let tab = project.and_then(|project| project.tabs.iter().find(|tab| tab.id == agent.tab));
    let named = |title: &str| Some(title.trim().to_owned()).filter(|title| !title.is_empty());
    let prompt = agent
        .server
        .is_local()
        .then(|| prompts.get(&agent.session))
        .flatten();
    let title = tab
        .and_then(|tab| tab.custom_title.as_deref())
        .and_then(named)
        .or_else(|| prompt.and_then(|prompt| named(prompt)))
        .or_else(|| tab.and_then(|tab| named(tab.title(Some(agent.pane)))))
        .unwrap_or_else(|| provider.to_owned());
    let detail = [
        model.agents_location(agent.project),
        if title == provider {
            String::new()
        } else {
            provider.to_owned()
        },
        if agent.server.is_local() {
            String::new()
        } else {
            model.server_label(agent.server)
        },
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    (title, detail)
}

fn command(
    agent: &RunningAgent,
    prompts: &HashMap<SessionId, String>,
    model: &AppModel,
) -> Command<Handler> {
    let project = model.state.project(agent.project);
    let provider = agent.provider.name();
    let (title, detail) = label(agent, prompts, model);
    let directory = project
        .map(|project| project.directory.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (target, tab, pane) = (agent.project, agent.tab, agent.pane);
    let handler: Handler = Rc::new(move |model, window, cx| {
        model.focus_agent(target, tab, pane, cx);
        model.focus_active(window, cx);
        cx.notify();
    });
    Command::new(
        format!("agent-{}-{}", agent.server, agent.session.get()),
        title,
        handler,
    )
    .keywords(format!("agent {provider} {detail} {directory}"))
    .detail(detail)
    .leading(PickerLeading::Asset(icon(agent.provider)))
    .badge(status_name(agent.status))
}

fn icon(provider: AgentProvider) -> SharedString {
    let name = match provider {
        AgentProvider::Claude => "claude",
        AgentProvider::Codex => "codex",
        AgentProvider::OpenCode => "opencode",
        AgentProvider::Cursor => "cursor",
        AgentProvider::Copilot => "copilot",
        AgentProvider::Droid => "factory",
        AgentProvider::Pi => "pi",
        AgentProvider::Grok => "grok",
        AgentProvider::Kiro => "kiro",
        AgentProvider::Xal => "xal",
        AgentProvider::Antigravity => "antigravity",
        AgentProvider::OhMyPi => "omp",
        AgentProvider::Hermes => "hermes",
        AgentProvider::Unrecognized(_) => return "icons/terminal.svg".into(),
    };
    format!("icons/provider-{name}.svg").into()
}
