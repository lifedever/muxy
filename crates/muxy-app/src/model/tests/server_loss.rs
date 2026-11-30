use super::*;

fn launch(
    cx: &mut TestAppContext,
) -> (
    Entity<AppModel>,
    &mut VisualTestContext,
    std::sync::mpsc::Receiver<(u64, Work)>,
) {
    let (boot, requests) = stub_boot(AppState::bootstrap().expect("state"));
    let (view, cx) = cx.add_window_view(|window, cx| AppModel::new(boot, window, cx));
    cx.run_until_parked();
    view.update(cx, |model, _| {
        model.servers.local.connection = ConnectionState::Ready;
    });
    (view, cx, requests)
}

fn deliver(view: &Entity<AppModel>, cx: &mut VisualTestContext, updates: Vec<Update>) {
    view.update(cx, |model, cx| {
        for update in updates {
            model.receive((ServerId::local(), 1, update), cx);
        }
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_server_that_drops_unannounced_offers_to_connect_again(cx: &mut TestAppContext) {
    let (view, cx, requests) = launch(cx);
    deliver(&view, cx, vec![Update::Event(ClientEvent::Disconnected)]);
    let (title, _) = cx.pending_prompt().expect("server loss prompt");
    assert_eq!(title, crate::model::server_loss::TITLE);
    cx.simulate_prompt_answer("Connect");
    cx.run_until_parked();
    assert!(
        requests
            .try_iter()
            .any(|(generation, work)| generation == 2 && matches!(work, Work::Connect))
    );
}

#[gpui::test]
fn connecting_again_before_the_prompt_shows_skips_it(cx: &mut TestAppContext) {
    let (view, cx, _requests) = launch(cx);
    view.update(cx, |model, cx| {
        model.receive(
            (
                ServerId::local(),
                1,
                Update::Event(ClientEvent::Disconnected),
            ),
            cx,
        );
        model.connect_server(ServerId::local(), cx);
    });
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn stopping_the_server_from_settings_stays_quiet(cx: &mut TestAppContext) {
    let (view, cx, _requests) = launch(cx);
    view.update(cx, |model, _| model.server_preferences.control_busy = true);
    let stopped = Update::ServerStopped {
        restart: false,
        result: Ok(()),
    };
    deliver(
        &view,
        cx,
        vec![stopped, Update::Event(ClientEvent::Disconnected)],
    );
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn an_announced_restart_reconnects_without_asking(cx: &mut TestAppContext) {
    let (view, cx, _requests) = launch(cx);
    deliver(
        &view,
        cx,
        vec![
            Update::Event(ClientEvent::ServerRestarting),
            Update::Event(ClientEvent::Disconnected),
        ],
    );
    assert!(!cx.has_pending_prompt());
    view.update(cx, |model, _| {
        assert!(model.servers.local.connection == ConnectionState::Connecting);
    });
}
