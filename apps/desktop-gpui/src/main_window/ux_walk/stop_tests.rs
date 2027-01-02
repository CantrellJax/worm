//! A stop at every moment between an outside walk's request and its recording. The session and the
//! recording engine are the real ones; only the picture comes from a camera without a device, so
//! that no test asks for a permission.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use cap_recording::{
    feeds::camera::synthetic::SyntheticCamera, sources::screen_capture::ScreenCaptureTarget,
};
use gpui::{AppContext as _, Entity, TestAppContext};

use super::{DEVICE_POLL, DiatribeStart, external, stop, tests::Recorder};
use crate::{
    deeplink,
    i18n::tr,
    menus,
    recording::{DeviceOrModelID, RecordingMode, StartConfig},
    session::{Phase, RecordingSession},
    ux_walk_journal::Kind,
};

const MODES: [RecordingMode; 2] = [RecordingMode::Studio, RecordingMode::Instant];

struct App {
    recorder: Recorder,
    session: Entity<RecordingSession>,
    camera: SyntheticCamera,
    /// The camera has not delivered a picture yet.
    dark: Cell<bool>,
    library: PathBuf,
    runtime: tokio::runtime::Runtime,
}

impl App {
    /// The app with a countdown of this many seconds and a library of its own.
    fn open(countdown: u32, cx: &mut TestAppContext) -> Self {
        let recorder = Recorder::open(cx);
        let library = recorder.settings.path().join("library");
        let store = recorder.settings.path().join("store");
        std::fs::create_dir(&library).unwrap();
        let settings = serde_json::json!({
            "general_settings": {
                "recordingsPath": library,
                "recordingCountdown": countdown,
                "serverUrl": "http://127.0.0.1:9"
            },
            "auth": { "user_id": "owner", "secret": { "api_key": "test" } }
        });
        std::fs::write(&store, settings.to_string()).unwrap();
        let config = recorder.settings.path().join("ux-walk");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .on_thread_start(move || {
                crate::store::set_test_tauri_store_path(Some(store.clone()));
                crate::ux_walk_preferences::TEST_CONFIG_DIRECTORY.set(Some(config.clone()));
            })
            .build()
            .unwrap();
        cx.executor().allow_parking();
        cx.update(|cx| gpui_tokio::init_from_handle(cx, runtime.handle().clone()));
        let camera = {
            let _entered = runtime.enter();
            let format = cap_media_info::RawVideoFormat::Nv12;
            let frames = cap_media_info::VideoInfo::from_raw(format, WIDTH, HEIGHT, 30);
            SyntheticCamera::spawn("camera", frames)
        };
        let session = cx.update(|cx| RecordingSession::global(cx));
        Self {
            recorder,
            session,
            camera,
            dark: Cell::new(false),
            library,
            runtime,
        }
    }

    fn start(&self, id: &str, mode: RecordingMode, cx: &mut TestAppContext) {
        let (mut request, _) = self.recorder.walk(id);
        request.directory = self.recorder.settings.path().join(id);
        request.kind = Kind::Diatribe;
        let feed = self.runtime.block_on(self.camera.lock()).unwrap();
        let config = StartConfig {
            mode,
            // An Instant recording needs an account in tests only.
            instant_account: crate::auth::UploadRequestContext::for_recording(),
            instant_resolution_choice: None,
            target: ScreenCaptureTarget::CameraOnly,
            microphone: None,
            camera: Some(DeviceOrModelID::DeviceID("camera".into())),
            camera_picture: None,
            device_settings: Default::default(),
            input_readiness: Default::default(),
            system_audio: false,
            excluded_windows: Vec::new(),
            camera_feed: Some((*feed).clone()),
            mic_feed: None,
            mic_meter: None,
            start_gate: None,
            ux_walk: Some(request),
        };
        drop(feed);
        self.session.update(cx, |session, cx| {
            session.start(config, cx);
            session.silence_start_cue();
            assert_eq!(session.phase, Phase::Starting);
        });
    }

    fn stop(&self, id: &str, cx: &mut TestAppContext) {
        cx.update(|cx| stop::stop(id, cx));
    }

    fn phase(&self, cx: &mut TestAppContext) -> Phase {
        self.session.read_with(cx, |session, _| session.phase)
    }

    /// Lets the app and the engine run until `done`, with the app's clock `tick` faster per turn.
    fn until(
        &self,
        what: &str,
        tick: Duration,
        cx: &mut TestAppContext,
        mut done: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(30);
        cx.run_until_parked();
        while !done(cx) {
            assert!(Instant::now() < deadline, "never: {what}");
            if !self.dark.get() {
                let _ = self.camera.try_push_native(frame());
            }
            std::thread::sleep(Duration::from_millis(5));
            cx.executor().advance_clock(tick);
            cx.run_until_parked();
        }
    }

    /// The caller hears that the walk was stopped, and not before nothing is left of it.
    fn hears_stopped(&self, id: &str, step: &str, cx: &mut TestAppContext) {
        self.until(step, Duration::from_millis(100), cx, |cx| {
            let told = state(id) == external::State::Failed;
            if told {
                let (phase, settling, recording) = self.session.read_with(cx, |session, _| {
                    (
                        session.phase,
                        session.capture_settling(),
                        session.has_recording(),
                    )
                });
                assert_eq!(phase, Phase::Idle, "{step}");
                assert!(
                    !settling && !recording,
                    "{step}: told while the capture still runs"
                );
                assert_eq!(entries(&self.library), Vec::<PathBuf>::new(), "{step}");
            }
            told
        });
        assert_eq!(self.error(cx), None, "{step}: it failed by itself");
        let ended = external::read(id).unwrap();
        assert_eq!(ended.error.as_deref(), Some(stop::STOPPED), "{step}");
        assert_eq!(ended.folder, None, "{step}");
        assert!(!self.recorder.settings.path().join(id).exists(), "{step}");
    }

    /// Starts a walk and lets it record for a moment.
    fn record(&self, id: &str, mode: RecordingMode, cx: &mut TestAppContext) {
        self.start(id, mode, cx);
        self.until("it records", SECOND, cx, |cx| {
            self.phase(cx) != Phase::Starting
        });
        assert_eq!(self.error(cx), None, "{id}");
        assert_eq!(self.phase(cx), Phase::Recording { paused: false }, "{id}");
        assert_eq!(state(id), external::State::Recording);
        let begun = Instant::now();
        self.until("a moment of recording", STILL, cx, |_| {
            begun.elapsed() > Duration::from_millis(500)
        });
    }

    /// A walk that gets to record and is then stopped is kept.
    fn is_kept(&self, id: &str, mode: RecordingMode, cx: &mut TestAppContext) {
        self.record(id, mode, cx);
        self.stop(id, cx);
        assert!(!external::called_off(Some(id)), "an ordinary stop");
        self.until("the recording is saved", SECOND, cx, |cx| {
            self.phase(cx) == Phase::Idle && state(id) != external::State::Recording
        });
        assert_eq!(self.error(cx), None, "{id}");
        assert_eq!(entries(&self.library).len(), 1, "the recording is kept");
        assert!(external::read(id).unwrap().folder.is_some());
        std::fs::remove_dir_all(&entries(&self.library)[0]).unwrap();
    }

    fn error(&self, cx: &mut TestAppContext) -> Option<String> {
        self.session
            .read_with(cx, |session, _| session.error.clone())
    }
}

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const SECOND: Duration = Duration::from_secs(1);
/// The app's clock stands still, so the countdown does not go on.
const STILL: Duration = Duration::ZERO;

fn state(id: &str) -> external::State {
    external::read(id).unwrap().state
}

/// The recordings in the library.
fn entries(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "cap"))
        .collect()
}

/// A grey picture taken now.
fn frame() -> cap_recording::NativeCameraFrame {
    use cidre::cm;
    let now = cidre::mach::abs_time();
    let base = cidre::mach::TimeBaseInfo::new();
    let nanos = now as i128 * i128::from(base.numer) / i128::from(base.denom);
    let grey = vec![128; (WIDTH * HEIGHT * 4) as usize];
    let picture =
        cap_verify::fixture_avf::pixel_buffer(WIDTH as usize, HEIGHT as usize, &grey).unwrap();
    let format = cm::VideoFormatDesc::with_image_buf(&picture).unwrap();
    let timing = cm::SampleTimingInfo {
        duration: cm::Time::new(1, 30),
        pts: cm::Time::new(nanos as i64, 1_000_000_000),
        dts: cm::Time::invalid(),
    };
    let sample_buf =
        cm::SampleBuf::with_image_buf(&picture, true, None, std::ptr::null(), &format, &timing)
            .unwrap();
    cap_recording::NativeCameraFrame {
        sample_buf,
        timestamp: cap_timestamp::Timestamp::MachAbsoluteTime(
            cap_timestamp::MachAbsoluteTimestamp::new(now),
        ),
    }
}

#[gpui::test]
fn a_walk_stopped_during_its_countdown_never_opens_a_capture(cx: &mut TestAppContext) {
    let app = App::open(3, cx);
    for (id, mode) in ["studio", "instant"].into_iter().zip(MODES) {
        app.start(id, mode, cx);
        app.stop(id, cx);
        app.hears_stopped(id, "countdown", cx);
        cx.executor().advance_clock(5 * SECOND);
        cx.run_until_parked();
        assert_eq!(app.phase(cx), Phase::Idle, "nothing starts later");
    }
    app.is_kept("next", RecordingMode::Studio, cx);
}

/// Without a first frame there is no recording to finish, which must not leave a failed one.
#[gpui::test]
fn a_walk_stopped_while_its_capture_opens_leaves_nothing(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    app.dark.set(true);
    for (id, mode) in ["studio", "instant"].into_iter().zip(MODES) {
        app.start(id, mode, cx);
        assert!(
            app.session
                .read_with(cx, |session, _| session.capture_settling())
        );
        app.stop(id, cx);
        cx.run_until_parked();
        if app
            .session
            .read_with(cx, |session, _| session.capture_settling())
        {
            assert_eq!(
                state(id),
                external::State::Stopping,
                "it says it is stopping"
            );
        }
        app.hears_stopped(id, "capture opening", cx);
    }
    app.dark.set(false);
    app.is_kept("next", RecordingMode::Instant, cx);
}

#[gpui::test]
fn a_walk_stopped_with_its_capture_ready_leaves_nothing(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    for (id, mode) in ["studio", "instant"].into_iter().zip(MODES) {
        app.start(id, mode, cx);
        app.until("capture ready", STILL, cx, |cx| {
            app.session
                .read_with(cx, |session, _| session.capture_ready())
        });
        assert_eq!(entries(&app.library).len(), 1, "the capture has its folder");
        app.stop(id, cx);
        app.hears_stopped(id, "capture ready", cx);
    }
    app.is_kept("next", RecordingMode::Studio, cx);
}

/// The countdown can end before a slow device has delivered: the session then has nothing to stop.
#[gpui::test]
fn a_walk_stopped_after_its_countdown_waits_for_the_late_capture(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    for (id, mode) in ["studio", "instant"].into_iter().zip(MODES) {
        app.start(id, mode, cx);
        app.session.update(cx, |session, _| session.end_countdown());
        app.stop(id, cx);
        assert_eq!(app.phase(cx), Phase::Starting);
        assert_eq!(
            state(id),
            external::State::Stopping,
            "it says it is stopping"
        );
        app.hears_stopped(id, "late capture", cx);
    }
    app.is_kept("next", RecordingMode::Instant, cx);
}

#[gpui::test]
fn a_walk_stopped_once_it_records_is_kept(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    for (id, mode) in ["studio", "instant"].into_iter().zip(MODES) {
        app.is_kept(id, mode, cx);
    }
}

#[gpui::test]
fn cancel_in_the_bar_is_told_to_the_caller_the_same_way(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    app.start("cancelled", RecordingMode::Studio, cx);
    app.until("capture ready", STILL, cx, |cx| {
        app.session
            .read_with(cx, |session, _| session.capture_ready())
    });
    app.session.update(cx, |session, cx| session.stop(cx));
    app.hears_stopped("cancelled", "cancel", cx);
}

#[gpui::test]
fn a_stop_for_one_walk_never_ends_another(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    app.start("recording", RecordingMode::Studio, cx);
    app.recorder.walk("waiting");
    app.stop("waiting", cx);
    app.until("it records", SECOND, cx, |cx| {
        app.phase(cx) != Phase::Starting
    });
    assert_eq!(app.phase(cx), Phase::Recording { paused: false });
    app.until("the other one is stopped", DEVICE_POLL, cx, |_| {
        state("waiting") == external::State::Failed
    });
    app.stop("waiting", cx);
    app.stop("unknown", cx);
    cx.run_until_parked();
    assert_eq!(app.phase(cx), Phase::Recording { paused: false });
    assert_eq!(state("recording"), external::State::Recording);
    app.stop("recording", cx);
    assert_ne!(app.phase(cx), Phase::Recording { paused: false });
}

/// A restart throws the first take away and starts again under the same id.
#[gpui::test]
fn a_walk_stopped_while_it_restarts_does_not_record_again(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    for (id, mode, discarded_first) in [
        ("studio-discarding", RecordingMode::Studio, false),
        ("studio-counting", RecordingMode::Studio, true),
        ("instant-discarding", RecordingMode::Instant, false),
        ("instant-counting", RecordingMode::Instant, true),
    ] {
        app.record(id, mode, cx);
        app.session.update(cx, |session, cx| session.restart(cx));
        assert_eq!(app.phase(cx), Phase::Stopping);
        if discarded_first {
            app.until("it starts again", STILL, cx, |cx| {
                app.phase(cx) == Phase::Starting
            });
            app.session
                .update(cx, |session, _| session.silence_start_cue());
        }
        app.stop(id, cx);
        app.until("the caller hears it", SECOND, cx, |cx| {
            assert_ne!(app.phase(cx), Phase::Recording { paused: false }, "{id}");
            let told = state(id) == external::State::Failed;
            assert!(!told || entries(&app.library).is_empty(), "{id}");
            told
        });
        assert_eq!(app.phase(cx), Phase::Idle, "{id}");
        assert_eq!(app.error(cx), None, "{id}");
    }
    app.is_kept("next", RecordingMode::Studio, cx);
}

#[gpui::test]
fn quitting_during_a_start_waits_until_nothing_is_left(cx: &mut TestAppContext) {
    let app = App::open(1, cx);
    app.start("quit", RecordingMode::Studio, cx);
    cx.update(|cx| menus::quit(menus::QuitSource::AppMenu, cx));
    assert!(
        !cx.update(|cx| menus::quit_is_certain(cx)),
        "the capture is still opening"
    );
    app.until("the app closes", Duration::from_millis(1), cx, |cx| {
        let certain = cx.update(|cx| menus::quit_is_certain(cx));
        assert!(!certain || entries(&app.library).is_empty());
        certain
    });
    assert!(external::called_off(Some("quit")));
}

/// What the caller hears of a walk that never reached the session, and that the recorder is free.
fn put_away(recorder: &Recorder, id: &str, cx: &mut TestAppContext) {
    settle(cx);
    let ended = external::read(id).unwrap();
    assert_eq!(ended.state, external::State::Failed, "{id}: {ended:?}");
    assert_eq!(ended.error.as_deref(), Some(stop::STOPPED), "{id}");
    assert!(
        !recorder.update(cx, |recorder, _| recorder.is_preparing_recording()),
        "{id}: the next start has to wait"
    );
    let session = cx.update(|cx| RecordingSession::global(cx));
    assert_eq!(
        session.read_with(cx, |session, _| session.phase),
        Phase::Idle
    );
}

/// One second passes, with everything that looks again every now and then.
fn settle(cx: &mut TestAppContext) {
    for _ in 0..10 {
        cx.executor().advance_clock(DEVICE_POLL);
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_walk_stopped_at_its_links_question_never_starts(cx: &mut TestAppContext) {
    let recorder = Recorder::open(cx);
    let ask = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| deeplink::start_walk_link(id, cx)).unwrap();
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "{id}");
    };
    ask("asked", cx);
    recorder.walk("another");
    cx.update(|cx| stop::stop("another", cx));
    settle(cx);
    assert_eq!(state("another"), external::State::Failed);
    assert!(
        recorder.update(cx, |recorder, _| recorder.prepares_outside("asked")),
        "another walk's stop leaves the question"
    );

    cx.update(|cx| stop::stop("asked", cx));
    put_away(&recorder, "asked", cx);
    cx.simulate_prompt_answer(tr::main::link_start::start());
    put_away(&recorder, "asked", cx);

    ask("next", cx);
    assert!(recorder.update(cx, |recorder, _| recorder.prepares_outside("next")));
}

/// A crash after a walk was called off leaves it "stopping", and its caller waits.
#[gpui::test]
fn a_walk_called_off_before_a_crash_is_settled_afterwards(cx: &mut TestAppContext) {
    let recorder = Recorder::open(cx);
    for id in ["stopped-again", "app-opened"] {
        recorder.walk(id);
        external::update(Some(id), |status| status.call_off());
        assert_eq!(state(id), external::State::Stopping);
    }
    cx.update(|cx| stop::stop("stopped-again", cx));
    put_away(&recorder, "stopped-again", cx);
    assert_eq!(state("app-opened"), external::State::Stopping);

    recorder.walk("saving");
    external::update(Some("saving"), |status| {
        status.advance(
            external::State::Stopping,
            "Saving…",
            Some(Path::new("/walk")),
        )
    });
    external::app_opened();
    put_away(&recorder, "app-opened", cx);
    assert_eq!(
        state("saving"),
        external::State::Stopping,
        "it was recorded"
    );
}

#[gpui::test]
fn a_walk_stopped_while_the_devices_are_listed_frees_the_recorder(cx: &mut TestAppContext) {
    let recorder = Recorder::open(cx);
    let (mut request, _) = recorder.walk("devices");
    request.kind = Kind::Diatribe;
    recorder.update(cx, |recorder, cx| {
        recorder.enumerating = true;
        recorder.start_diatribe_request(DiatribeStart::OneShot, None, Ok(request), cx);
        assert!(recorder.prepares_outside("devices"));
    });
    cx.update(|cx| stop::stop("devices", cx));
    put_away(&recorder, "devices", cx);
}

#[gpui::test]
fn a_walk_stopped_while_chrome_opens_waits_for_that_window(cx: &mut TestAppContext) {
    let recorder = Recorder::open(cx);
    let (request, window) = recorder.walk("chrome");
    recorder.update(cx, |recorder, _| {
        recorder.walk.opening = true;
        recorder.walk.outside = Some("chrome".into());
    });
    cx.update(|cx| stop::stop("chrome", cx));
    settle(cx);
    assert_eq!(
        state("chrome"),
        external::State::Stopping,
        "the window is still to come"
    );
    let opened = recorder.update(cx, |recorder, cx| {
        recorder.external_walk_opened(request, Ok(window), true, cx)
    });
    assert_eq!(opened, Err(stop::STOPPED.to_string()));
    put_away(&recorder, "chrome", cx);
}

#[gpui::test]
fn a_walk_stopped_at_a_question_of_the_recorder_never_starts(cx: &mut TestAppContext) {
    let recorder = Recorder::open(cx);
    let open = |id: &str, cx: &mut TestAppContext| {
        let (request, window) = recorder.walk(id);
        recorder.update(cx, |recorder, cx| {
            recorder
                .external_walk_opened(request, Ok(window), true, cx)
                .unwrap()
        });
        cx.run_until_parked();
    };
    crate::recording::TEST_AVAILABLE_BYTES.set(Some(700 * 1024 * 1024));
    open("storage", cx);
    assert!(cx.has_pending_prompt());
    cx.update(|cx| stop::stop("storage", cx));
    put_away(&recorder, "storage", cx);
    cx.simulate_prompt_answer(tr::main::storage::record_anyway());
    put_away(&recorder, "storage", cx);

    crate::store::set_recording_microphone_off(false);
    open("microphone", cx);
    assert!(recorder.update(cx, |recorder, _| recorder.microphone_warning.is_some()));
    cx.update(|cx| stop::stop("microphone", cx));
    put_away(&recorder, "microphone", cx);
    assert!(recorder.update(cx, |recorder, _| recorder.microphone_warning.is_none()));
}
