//! Cydonia — desktop client for ACP agents.

// No console window beside the app. Debug builds keep one for their output.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::Result;
use bezel::{
    gpui::{App, TaskExt as _},
    gpui_platform,
};
#[cfg(unix)]
use cupola::client::ssh::askpass::Helper;
#[cfg(unix)]
use gui::model::machines;
use gui::{
    agent, boot,
    model::{http, media, migrate, settings, state, update},
    view::{
        keymap::hotkey::{self, Hotkey as _},
        window::{menubar, root},
    },
};
use std::{process::ExitCode, sync::Arc};

/// What the system knows this app as, matching `CFBundleIdentifier` in
/// `bundle/Info.plist`. A notification is posted under it, and a build whose
/// identity says nothing posts under nothing.
const BUNDLE_ID: &str = "sh.cydonia";

fn main() -> Result<ExitCode> {
    // ssh running this binary to ask for a password or a code, which a
    // window answers — see `cupola::client::ssh::askpass`. Nothing else starts.
    #[cfg(unix)]
    if let Some(helper) = Helper::from_env() {
        return Ok(helper.main());
    }
    // A rollback's last step, run by the swap once the app has quit — see
    // `update::restore_mode`. Nothing else starts.
    if let Some(restored) = update::restore_mode() {
        return restored.map(|()| ExitCode::SUCCESS);
    }
    // First of all, and while this is still the only thread: it writes the
    // process environment, and everything downstream of it — an agent spawned
    // by name, an `npm` the installer runs — resolves against what it leaves.
    runtime::agent::path::adopt();
    // Ahead of both readers: it moves keys between the two files, and either
    // one read first would be read from before the move.
    migrate::run();
    let settings = settings::load()?;
    // This launch alone asks for the welcome project; the reopen below does
    // not.
    let state = state::State {
        welcome: state::welcome(),
        ..state::restore()
    };
    let app = gpui_platform::application();
    let client = http::Client::new(app.background_executor());
    let app = app.with_http_client(Arc::new(client));
    // The Dock icon and a second launch both land here. ⌘W leaves the app
    // running with no window, as it does in every other mac app, so this is
    // the way back to one.
    app.on_reopen(|cx| {
        if cx
            .windows()
            .iter()
            .any(|window| window.downcast::<root::Cydonia>().is_some())
        {
            return;
        }
        let Ok(settings) = settings::load() else {
            return;
        };
        root::open(settings, state::restore(), cx).detach_and_log_err(cx);
    });
    app.run(move |cx: &mut App| {
        // Before any window or notification: it is the name and identity the
        // system presents this app under — see [`gui::model::notify`].
        cx.set_app_identity(BUNDLE_ID, "Cydonia");
        root::on_notification(cx);
        boot::init(&settings, cx);
        // And the one key the app does not hold itself, which is nothing at
        // all until somebody asks for one — see [`gui::view::keymap::hotkey`].
        hotkey::Here::apply(settings.shortcuts.activate(), cx);
        // Where a pasted screenshot's bytes go, which is the app's to say.
        media::init(settings.pasting(), cx);
        // Ahead of the menu bar, which asks whether this build has an updater
        // at all before it puts an item there for one.
        update::init(settings.auto_update, cx);
        #[cfg(unix)]
        machines::init(cx);
        // Before the window, whose workspace loads the agents' icons on open.
        agent::init(cx);
        // Last: it reads every binding above off the keymap to put the
        // shortcuts beside its items.
        menubar::init(cx);

        root::open(settings, state, cx).detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(ExitCode::SUCCESS)
}
