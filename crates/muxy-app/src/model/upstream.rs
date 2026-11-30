use std::io::Read;
use std::time::Duration;

use gpui::{AsyncApp, Context, SharedString};
use muxy_core::release::{Version, is_newer};
use muxy_ui::dialog::{Parent, choose};
use muxy_ui::tr;

use super::AppModel;

const FEED: &str = "https://github.com/muxy-app/muxy/releases/latest/download/update.json";
const RELEASE: &str = "https://github.com/muxy-app/muxy/releases/tag/v";
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const ANNOUNCED: &str = "upstream-announced";
const LIMIT: u64 = 65_536;

fn base(version: &str) -> Option<&str> {
    let base = version.strip_suffix("-local")?;
    matches!(Version::parse(base), Some(Version::Stable(_))).then_some(base)
}

fn local_base() -> Option<&'static str> {
    let installed = muxy_core::executable::current_path()
        .is_ok_and(|path| path.to_string_lossy().contains(".app/Contents/MacOS/"));
    installed.then(|| base(env!("CARGO_PKG_VERSION"))).flatten()
}

fn version_in(feed: &[u8]) -> Result<String, String> {
    let feed: serde_json::Value =
        serde_json::from_slice(feed).map_err(|error| error.to_string())?;
    feed["version"]
        .as_str()
        .filter(|version| matches!(Version::parse(version), Some(Version::Stable(_))))
        .map(str::to_owned)
        .ok_or_else(|| tr!("Invalid update version").to_string())
}

fn latest() -> Result<String, String> {
    let client = crate::proxy::configure(
        reqwest::blocking::Client::builder()
            .user_agent(concat!("Muxy/", env!("CARGO_PKG_VERSION")))
            .https_only(true)
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(60)),
    )
    .and_then(reqwest::blocking::ClientBuilder::build)
    .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    client
        .get(FEED)
        .header(reqwest::header::CACHE_CONTROL, "no-cache")
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| error.to_string())?
        .take(LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    version_in(&bytes)
}

impl AppModel {
    pub(super) fn watch_upstream(&mut self, cx: &mut Context<Self>) {
        let Some(base) = local_base() else {
            return;
        };
        let record = self.path.with_file_name(ANNOUNCED);
        cx.spawn(async move |model, cx| {
            loop {
                let found = cx.background_executor().spawn(async { latest() }).await;
                if let Ok(latest) = found
                    && is_newer(&latest, base)
                    && std::fs::read_to_string(&record).ok().as_deref() != Some(latest.as_str())
                {
                    let _ = std::fs::write(&record, &latest);
                    if model
                        .update(cx, |model, cx| model.announce_upstream(base, latest, cx))
                        .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor().timer(INTERVAL).await;
            }
        })
        .detach();
    }

    pub(super) fn check_upstream(manual: bool, cx: &mut Context<Self>) -> bool {
        let Some(base) = local_base() else {
            return false;
        };
        if manual {
            cx.spawn(async move |model, cx| {
                let found = cx.background_executor().spawn(async { latest() }).await;
                let _ = model.update(cx, |model, cx| match found {
                    Ok(latest) if is_newer(&latest, base) => {
                        model.announce_upstream(base, latest, cx);
                    }
                    Ok(_) => model.tell(
                        tr!("No Newer Release"),
                        tr!(
                            "This build is based on Muxy %@, the latest official release.",
                            base
                        ),
                        cx,
                    ),
                    Err(error) => model.tell(tr!("Could Not Check for Updates"), error.into(), cx),
                });
            })
            .detach();
        }
        true
    }

    fn announce_upstream(&mut self, base: &'static str, latest: String, cx: &mut Context<Self>) {
        let page = format!("{RELEASE}{latest}");
        self.ask_dialog(
            self.window,
            async move |parent, cx| {
                let title = tr!("Muxy %@ Is Available", &latest);
                let message = tr!(
                    "This build is based on Muxy %@ and doesn't update itself.",
                    base
                );
                ask(
                    parent,
                    &title,
                    &message,
                    &[tr!("View Release"), tr!("OK")],
                    cx,
                )
                .await
            },
            move |model, answer, cx| {
                model.focus_owner.request_active_pane();
                if answer == Some(0) {
                    model.open_externally(page, None, cx);
                }
            },
            cx,
        );
    }

    fn tell(&mut self, title: SharedString, message: SharedString, cx: &mut Context<Self>) {
        self.ask_dialog(
            self.window,
            async move |parent, cx| ask(parent, &title, &message, &[tr!("OK")], cx).await,
            |model, _, _| model.focus_owner.request_active_pane(),
            cx,
        );
    }
}

async fn ask(
    parent: &Parent,
    title: &str,
    message: &str,
    labels: &[SharedString],
    cx: &mut AsyncApp,
) -> Option<usize> {
    let labels: Vec<&str> = labels.iter().map(SharedString::as_str).collect();
    choose(parent, title, message, &labels, cx)
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::{base, version_in};
    use muxy_core::release::Version;

    #[test]
    fn this_build_is_never_taken_for_an_official_release() {
        assert!(Version::parse(env!("CARGO_PKG_VERSION")).is_none());
        assert!(Version::parse("2.6.0-local").is_none());
    }

    #[test]
    fn a_local_version_names_the_official_release_it_builds_on() {
        assert_eq!(base("2.6.0-local"), Some("2.6.0"));
        assert_eq!(base("2.0.0-beta-0"), None);
        assert_eq!(base("2.6.0-beta.5-local"), None);
        assert_eq!(base("2.6.0"), None);
    }

    #[test]
    fn only_a_stable_version_in_the_feed_counts() {
        assert_eq!(version_in(br#"{"version":"2.7.0"}"#), Ok("2.7.0".into()));
        assert!(version_in(br#"{"version":"2.7.0-beta.3"}"#).is_err());
        assert!(version_in(br#"{"version":"2.7.0-local"}"#).is_err());
        assert!(version_in(b"<html>").is_err());
    }
}
