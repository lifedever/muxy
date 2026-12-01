use std::collections::HashMap;

use gpui::{Context, Window};
use muxy_app_core::session_link::SessionLink;
use muxy_protocol::SessionId;
use serde_json::{Value, json};

use super::{palette, switcher};
use crate::model::AppModel;
use crate::model::agents_panel::{AgentStatus, RunningAgent};

const SOCKET: &str = "agents.sock";
const CLOSING: &str = "Muxy is closing";

impl AppModel {
    pub(crate) fn serve_agents(window: &mut Window, cx: &mut Context<Self>) {
        let Ok(path) = muxy_core::dirs::muxy_dir().map(|directory| directory.join(SOCKET)) else {
            return;
        };
        let (socket, requests) = match crate::app_socket::listen(&path) {
            Ok(listening) => listening,
            Err(error) => {
                crate::diagnostics::event("agents.socket", format_args!("error={error}"));
                return;
            }
        };
        cx.spawn_in(window, async move |model, cx| {
            let _socket = socket;
            while let Ok(incoming) = requests.recv().await {
                let verb = incoming.request.verb.clone();
                match verb.as_str() {
                    "agents.list" => {
                        let Ok(sessions) = model.update(cx, |model, _| {
                            palette::claude_sessions(&model.running_agents())
                        }) else {
                            incoming.reply(Err(CLOSING.into()));
                            break;
                        };
                        let prompts = cx
                            .background_executor()
                            .spawn(async move { palette::last_prompts(&sessions) })
                            .await;
                        let Ok(list) = model.update(cx, |model, _| model.agents_listing(&prompts))
                        else {
                            incoming.reply(Err(CLOSING.into()));
                            break;
                        };
                        incoming.reply(Ok(list));
                    }
                    verb => incoming.reply(Err(format!("unknown command {verb}"))),
                }
            }
        })
        .detach();
    }

    fn agents_listing(&self, prompts: &HashMap<SessionId, String>) -> Value {
        let recent: Vec<_> = self.state.window().recent_panes().collect();
        let ranked = switcher::ranked(self.running_agents(), &recent, self.active_pane());
        let agents: Vec<Value> = ranked
            .into_iter()
            .map(|(agent, current)| {
                let (title, detail) = palette::label(&agent, prompts, self);
                let server = if agent.server.is_local() {
                    Some(None)
                } else {
                    self.state.server_identity(agent.server).map(Some)
                };
                let link = server.map(|server| {
                    SessionLink {
                        session: agent.session,
                        server,
                        split: None,
                    }
                    .to_link()
                });
                json!({
                    "id": listed_id(&agent),
                    "title": title,
                    "detail": detail,
                    "status": status_key(agent.status),
                    "current": current,
                    "link": link,
                })
            })
            .collect();
        json!({ "agents": agents })
    }
}

fn listed_id(agent: &RunningAgent) -> String {
    format!("{}:{}", agent.server, agent.session.get())
}

fn status_key(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::Blocked => "blocked",
        AgentStatus::Working => "working",
        AgentStatus::Completed => "completed",
        AgentStatus::Idle => "idle",
    }
}
