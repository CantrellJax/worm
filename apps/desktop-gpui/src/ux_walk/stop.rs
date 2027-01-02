//! The one place that stops a walk another app asked for (`ux_walk::external`).
//!
//! The line is `RecordingSession::activate`: the recording has begun and the bar counts. It runs
//! on the main thread, as every stop does, so a stop is always on one side of it. Past the line a
//! stop is an ordinary one and the walk is kept. Before it the walk is called off: its status
//! says so at once, whoever prepares it finds that there, and its caller hears that it was
//! stopped only when nothing of it is left: no capture, no recording folder, no Chrome window.

use std::time::Duration;

use gpui::App;

use super::external::{self, State};
use crate::{
    app_windows::AppWindows,
    session::{Phase, RecordingSession},
    ux_walk_browser,
};

pub const STOPPED: &str = "Stopped before it started.";
const POLL: Duration = Duration::from_millis(100);

/// Stops this walk and no other, wherever it stands.
pub fn stop(id: &str, cx: &mut App) {
    let session = RecordingSession::global(cx);
    if session.read(cx).holds_walk(id) {
        session.update(cx, |session, cx| session.stop(cx));
        // With its countdown over and its capture not ready yet, the session has nothing to stop:
        // it drops the capture when that arrives.
        if session.read(cx).phase == Phase::Starting {
            call_off(id, STOPPED, cx);
        }
    } else if let Some(status) = external::read(id) {
        if status.state == State::Starting {
            call_off(id, STOPPED, cx);
        } else if status.called_off() && !status.state.is_final() {
            // If the app closed unexpectedly after calling it off, nobody else tells its caller.
            let id = id.to_string();
            cx.defer(move |cx| settle(id, STOPPED.into(), cx));
        }
    }
}

/// This walk will not be recorded, for the reason `why`. Safe to call from inside the recorder or
/// the session; what the walk has open is closed right after.
pub fn call_off(id: &str, why: &str, cx: &mut App) {
    let mut called_off = false;
    external::update(Some(id), |status| {
        called_off = status.call_off();
        called_off
    });
    if called_off {
        let (id, why) = (id.to_string(), why.to_string());
        cx.defer(move |cx| settle(id, why, cx));
    }
}

fn settle(id: String, why: String, cx: &mut App) {
    let main = cx.global::<AppWindows>().main;
    let _ = main.update(cx, |recorder, _, cx| {
        recorder.cancel_outside_start(&id);
        cx.notify();
    });
    if nothing_left(&id, cx) {
        external::fail(Some(&id), &why);
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            if cx.update(|cx| nothing_left(&id, cx)) {
                external::fail(Some(&id), &why);
                return;
            }
        }
    })
    .detach();
}

/// Closes the walk's Chrome window once neither the session nor the recorder needs it.
fn nothing_left(id: &str, cx: &mut App) -> bool {
    let session = RecordingSession::global(cx).read(cx);
    if session.holds_walk(id) || session.capture_settling() {
        return false;
    }
    let main = cx.global::<AppWindows>().main;
    let preparing = main
        .update(cx, |recorder, _, _| recorder.prepares_outside(id))
        .unwrap_or(false);
    !preparing && ux_walk_browser::close_for_walk(id)
}
