use gpui::{AsyncApp, Context};
use muxy_app_core::ServerId;
use muxy_ui::dialog::{Parent, choose};
use muxy_ui::l10n::tr_key;
use muxy_ui::tr;

use super::{AppModel, Quitting};

pub(crate) const TITLE: &str = tr_key!("Server Disconnected");

impl AppModel {
    pub(super) fn explain_server_loss(&mut self, cx: &mut Context<Self>) {
        let local = ServerId::local();
        if self.quitting != Quitting::Idle
            || self.server_preferences.control_busy
            || self.updates.replacing()
            || !self.ready(local)
        {
            return;
        }
        let owner = cx.weak_entity();
        self.ask_dialog(
            self.window,
            async move |parent, cx| {
                let lost = owner
                    .read_with(cx, |model, _| model.connect_enabled(local))
                    .unwrap_or(false);
                if !lost {
                    return Ok(None);
                }
                prompt(parent, cx).await.map(Some)
            },
            move |model, answer, cx| {
                let Ok(Some(connect)) = answer else {
                    return;
                };
                model.focus_owner.request_active_pane();
                if connect && model.connect_enabled(local) {
                    model.connect_server(local, cx);
                }
            },
            cx,
        );
    }
}

async fn prompt(parent: &Parent, cx: &mut AsyncApp) -> Result<bool, String> {
    let title = muxy_ui::l10n::translate(TITLE);
    let message =
        tr!("Terminals on this computer won't respond until Muxy connects to the server again.");
    let labels = [tr!("Connect"), tr!("Not Now")];
    let labels = labels.each_ref().map(gpui::SharedString::as_str);
    let answer = choose(parent, &title, &message, &labels, cx)
        .await
        .map_err(|error| error.to_string())?;
    Ok(answer == Some(0))
}
