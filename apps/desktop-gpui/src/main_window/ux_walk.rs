use std::time::Duration;

use cap_recording::sources::screen_capture::ScreenCaptureTarget;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, StatefulInteractiveElement as _, Styled, Task, Window, div,
    prelude::FluentBuilder, px,
};

use super::{MainWindow, Mode, RecordingStartPermit, TargetType};
use crate::{
    app_windows,
    mode_choice::ModeChoice,
    session::Phase,
    theme::Theme,
    ui,
    ux_walk::{external, notes, stop},
    ux_walk_journal::Request,
};

pub(super) struct RecorderWalk {
    pub(super) selected: bool,
    /// The walk mode's Diatribe choice: voice and screen only, no walk window or console.
    pub(super) diatribe: bool,
    pub(super) opening: bool,
    /// A diatribe was asked for and the devices are not listed yet, as right after launch.
    pub(super) awaiting_devices: bool,
    /// The outside walk whose Chrome, devices or microphone are being looked up.
    pub(super) outside: Option<String>,
    replacing_window: bool,
    window_id: Option<String>,
    generation: u64,
    notice: Option<String>,
    key_warning: Option<String>,
    /// The "Notes & action items" default from Settings, refreshed while idle.
    notes_default: bool,
    /// The recorder's own flip of that default, for the next recording only.
    notes_choice: Option<bool>,
    /// Saved projects as (id, name), refreshed while idle.
    projects: Vec<(String, String)>,
    /// The project new walks and notes start in: the last one picked, else the default.
    project: Option<String>,
    project_menu: Option<ui::MenuState>,
    topic: Entity<ui::TextInputState>,
    speakers: Entity<ui::TextInputState>,
    _topic_events: gpui::Subscription,
    _speaker_events: gpui::Subscription,
    _key_watch: Task<()>,
}

fn watch_transcription_key(cx: &mut Context<MainWindow>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            let Ok((idle, transcribes, walk)) = this.update(cx, |this, cx| {
                (
                    this.session.read(cx).phase == Phase::Idle,
                    this.walk.selected || this.notes_on(cx),
                    this.walk.selected.then(|| {
                        (
                            this.walk.diatribe,
                            this.system_audio,
                            this.walk.speakers.read(cx).text().to_string(),
                        )
                    }),
                )
            }) else {
                return;
            };
            if idle {
                let (warning, notes_default, (projects, project)) = cx
                    .background_executor()
                    .spawn(async move {
                        let settings = crate::ux_walk::load().ok();
                        (
                            settings
                                .as_ref()
                                .filter(|_| transcribes)
                                .and_then(|settings| {
                                    let (solo, calls) = walk.map_or(
                                        (false, false),
                                        |(diatribe, system_audio, typed)| {
                                            // An Instant diatribe mixes system audio into the
                                            // microphone track, so it is never known to be solo.
                                            let solo = !(diatribe && system_audio)
                                                && one_speaker(settings, diatribe, &typed);
                                            (solo, solo && system_audio)
                                        },
                                    );
                                    crate::ux_walk::missing_key_warning(settings, solo).or_else(
                                        || {
                                            calls
                                                .then(|| {
                                                    crate::ux_walk::missing_call_key_warning(
                                                        settings,
                                                    )
                                                })
                                                .flatten()
                                        },
                                    )
                                }),
                            settings.as_ref().is_some_and(|settings| {
                                crate::ux_walk::enabled(settings, crate::ux_walk::RECORDING_NOTES)
                            }),
                            projects_now(),
                        )
                    })
                    .await;
                let updated = this.update(cx, |this, cx| {
                    if transcribes && this.walk.key_warning != warning {
                        this.walk.key_warning = warning;
                        cx.notify();
                    }
                    if this.walk.notes_default != notes_default {
                        this.walk.notes_default = notes_default;
                        cx.notify();
                    }
                    if this.walk.project_menu.is_none()
                        && (this.walk.projects != projects || this.walk.project != project)
                    {
                        this.walk.projects = projects;
                        this.walk.project = project;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
            cx.background_executor().timer(Duration::from_secs(5)).await;
        }
    })
}

/// Whether the next walk or diatribe names exactly one speaker: the recorder's field when a walk
/// asks who is speaking, else the saved names.
fn one_speaker(
    settings: &serde_json::Map<String, serde_json::Value>,
    diatribe: bool,
    typed: &str,
) -> bool {
    let saved = crate::ux_walk::text(settings, "speakers");
    let names = if !diatribe && crate::ux_walk::enabled(settings, "askSpeakers") {
        typed
    } else if saved.is_empty() {
        crate::ux_walk::text(settings, "me")
    } else {
        saved
    };
    names
        .split(',')
        .filter(|name| !name.trim().is_empty())
        .count()
        == 1
}

/// The saved projects and the one a new recording starts in. Small file reads only.
fn projects_now() -> (Vec<(String, String)>, Option<String>) {
    (
        crate::ux_walk_projects::quick_list(),
        crate::ux_walk_projects::recording_project(),
    )
}

impl RecorderWalk {
    pub(super) fn new(window: &mut Window, cx: &mut Context<MainWindow>) -> Self {
        let topic = cx.new(|cx| {
            let mut input = ui::TextInputState::single_line(window, cx);
            input.set_placeholder("What are you walking through?");
            input.set_text(
                crate::store::store_section(crate::store::RECORDING_SETTINGS)
                    .get("uxWalkTopic")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                cx,
            );
            input
        });
        let topic_events = cx.subscribe(&topic, |_: &mut MainWindow, input, event, cx| {
            if matches!(
                event,
                ui::TextInputEvent::Confirmed | ui::TextInputEvent::Blurred
            ) {
                crate::store::set_store_setting(
                    crate::store::RECORDING_SETTINGS,
                    "uxWalkTopic",
                    serde_json::Value::String(input.read(cx).text().to_string()),
                );
            }
            cx.notify();
        });
        let speakers = cx.new(|cx| {
            let mut input = ui::TextInputState::single_line(window, cx);
            input.set_placeholder("Speaker names, separated by commas");
            if let Ok(settings) = crate::ux_walk::load() {
                let speakers = crate::ux_walk::text(&settings, "speakers");
                input.set_text(
                    if speakers.is_empty() {
                        crate::ux_walk::text(&settings, "me")
                    } else {
                        speakers
                    }
                    .to_string(),
                    cx,
                );
            }
            input
        });
        let speaker_events = cx.subscribe(&speakers, |_: &mut MainWindow, input, event, cx| {
            if matches!(
                event,
                ui::TextInputEvent::Confirmed | ui::TextInputEvent::Blurred
            ) && let Err(error) = crate::ux_walk::save(
                "speakers",
                serde_json::Value::String(input.read(cx).text().to_string()),
            ) {
                tracing::warn!(%error, "saving speaker names");
            }
            cx.notify();
        });
        let notes_default = crate::ux_walk::load().is_ok_and(|settings| {
            crate::ux_walk::enabled(&settings, crate::ux_walk::RECORDING_NOTES)
        });
        let (projects, project) = projects_now();
        Self {
            selected: crate::store::ux_walk_selected(),
            diatribe: crate::store::ux_walk_diatribe(),
            opening: false,
            awaiting_devices: false,
            outside: None,
            replacing_window: false,
            window_id: None,
            generation: 0,
            notice: None,
            key_warning: None,
            notes_default,
            notes_choice: None,
            projects,
            project,
            project_menu: None,
            topic,
            speakers,
            _topic_events: topic_events,
            _speaker_events: speaker_events,
            _key_watch: watch_transcription_key(cx),
        }
    }
}

impl ModeChoice {
    pub(super) fn hover_title(self) -> &'static str {
        match self {
            Self::Capture(mode) => mode.hover_title(),
            Self::UxWalk => fork_brand::WALK_MODE_NAME,
        }
    }

    pub(super) fn header_title(self) -> &'static str {
        match self {
            Self::Capture(mode) => mode.header_title(),
            Self::UxWalk => fork_brand::WALK_MODE_NAME,
        }
    }
}

pub(super) fn system_audio_tooltip(
    theme: Theme,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    move |_, cx| {
        ui::Tooltip::new(
            &theme,
            "Record calls and sound from all apps, even when capturing one window. Microphone is separate.",
        )
        .view(cx)
    }
}

/// Where a diatribe was started from, which decides what happens to the walk mode around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiatribeStart {
    /// The walk mode's Diatribe choice: the Chrome window it kept for walks has no use now.
    Chosen,
    /// The Diatribe shortcut: records now and leaves the walk mode exactly as it was.
    OneShot,
}

impl DiatribeStart {
    fn closes_walk_window(self) -> bool {
        self == Self::Chosen
    }
}

/// What switching between walk and Diatribe does to the walk mode's Chrome window.
#[derive(Debug, PartialEq, Eq)]
enum WalkWindow {
    Keep,
    Reuse(String),
    Open,
}

fn walk_window_after_choice(diatribe: bool, opening: bool, prepared: Option<&str>) -> WalkWindow {
    match prepared {
        _ if diatribe => WalkWindow::Keep,
        Some(id) => WalkWindow::Reuse(id.to_string()),
        None if opening => WalkWindow::Keep,
        None => WalkWindow::Open,
    }
}

/// The microphone a diatribe would record with, as the recorder's microphone row shows it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum DiatribeMicrophone {
    Selected,
    Default(String),
    Pending,
    Missing,
}

impl DiatribeMicrophone {
    pub(super) fn resolve(
        selected: bool,
        microphones: &[crate::devices::MicrophoneOption],
        enumerating: bool,
    ) -> Self {
        match microphones.first() {
            None if enumerating => Self::Pending,
            None => Self::Missing,
            Some(_) if selected => Self::Selected,
            Some(default) => Self::Default(default.name.clone()),
        }
    }

    pub(super) fn can_start(&self) -> bool {
        matches!(self, Self::Selected | Self::Default(_))
    }
}

impl MainWindow {
    /// The topic belonged to the walk that just finished; the next walk starts without it.
    pub(crate) fn forget_walk_topic(&mut self, used: &str, cx: &mut Context<Self>) {
        if self.walk.topic.read(cx).text().trim() != used {
            return;
        }
        self.walk
            .topic
            .update(cx, |input, cx| input.set_text("", cx));
        crate::store::set_store_setting(
            crate::store::RECORDING_SETTINGS,
            "uxWalkTopic",
            serde_json::Value::String(String::new()),
        );
        cx.notify();
    }

    pub(super) fn diatribe_microphone(&self) -> DiatribeMicrophone {
        DiatribeMicrophone::resolve(
            self.microphone.is_some(),
            &self.devices.microphones,
            self.enumerating,
        )
    }

    pub(crate) fn mode_choice(&self, cx: &gpui::App) -> ModeChoice {
        // A picker opened by a screenshot shortcut takes a screenshot; one opened by a
        // recording shortcut keeps recording the selected walk.
        let other_capture = self.capture_mode.is_some_and(|mode| mode != Mode::Studio);
        if self.walk.selected
            && !other_capture
            && self.session.read(cx).editor_recording_target().is_none()
        {
            ModeChoice::UxWalk
        } else {
            ModeChoice::Capture(self.effective_mode(cx))
        }
    }

    pub(super) fn diatribe_selected(&self, cx: &gpui::App) -> bool {
        self.walk.diatribe && self.mode_choice(cx) == ModeChoice::UxWalk
    }

    /// Selects the walk mode. Its walk choice opens a fresh walk window; Diatribe opens nothing.
    pub(crate) fn set_ux_walk(&mut self, cx: &mut Context<Self>) {
        if self.session.read(cx).phase != Phase::Idle
            || self.is_preparing_recording()
            || self.session.read(cx).editor_recording_target().is_some()
        {
            return;
        }
        self.walk.replacing_window = true;
        self.set_mode(Mode::Studio, cx);
        self.walk.replacing_window = false;
        self.walk.selected = true;
        crate::store::set_ux_walk_selected(true);
        self.walk.generation = self.walk.generation.wrapping_add(1);
        cx.defer(crate::app_windows::dismiss_target_overlays);
        cx.defer(|cx| crate::tray::mode_changed(Mode::Studio, cx));
        cx.notify();
        if self.walk.diatribe {
            self.walk.opening = false;
            self.walk.notice = None;
            return;
        }
        let generation = self.walk.generation;
        self.walk.opening = true;
        self.walk.notice = Some("Opening a new Chrome window…".into());
        self.target = Some(TargetType::Window);
        self.selected_window = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::ux_walk_browser::open(None, None) })
                .await;
            let unused = result.as_ref().ok().map(|window| window.id.to_string());
            let close_unused = move || {
                if let Some(id) = &unused {
                    crate::ux_walk_browser::close_window(id);
                }
            };
            let late = close_unused.clone();
            let updated = this.update(cx, |this, cx| {
                if this.walk.generation != generation || !this.walk.selected {
                    close_unused();
                    return;
                }
                if this.session.read(cx).phase != Phase::Idle {
                    close_unused();
                    this.walk.opening = false;
                    this.walk.notice = None;
                    cx.notify();
                    return;
                }
                let main = cx.global::<app_windows::AppWindows>().main;
                cx.defer(move |cx| {
                    let current = main
                        .update(cx, |view, _, cx| {
                            view.walk.generation == generation
                                && view.walk.selected
                                && view.session.read(cx).phase == Phase::Idle
                        })
                        .unwrap_or(false);
                    if !current {
                        close_unused();
                        return;
                    }
                    // Restoring the recorder clears its old target; apply the new window afterwards.
                    app_windows::show_main_window(cx);
                    main.update(cx, |view, _, cx| {
                        view.walk.opening = false;
                        match result {
                            Ok(window) => {
                                view.devices.windows.retain(|known| known.id != window.id);
                                view.devices.windows.push(window.clone());
                                view.walk.window_id = Some(window.id.to_string());
                                view.selected_window = Some(window);
                                view.target = Some(TargetType::Window);
                                view.panel = None;
                                view.walk.notice = None;
                            }
                            Err(error) => view.walk.notice = Some(error),
                        }
                        cx.notify();
                    })
                    .ok();
                });
                cx.notify();
            });
            if updated.is_err() {
                late();
            }
        })
        .detach();
    }

    /// The walk mode's choice between walk and Diatribe, remembered for the next time. Switching
    /// never closes the prepared Chrome window, so switching back to a walk reuses it.
    pub(super) fn set_walk_diatribe(&mut self, diatribe: bool, cx: &mut Context<Self>) {
        if self.walk.diatribe == diatribe
            || self.session.read(cx).phase != Phase::Idle
            || self.is_preparing_recording()
        {
            return;
        }
        self.walk.diatribe = diatribe;
        crate::store::set_ux_walk_diatribe(diatribe);
        cx.notify();
        if !self.walk.selected {
            return;
        }
        self.walk_browser_closed();
        match walk_window_after_choice(diatribe, self.walk.opening, self.walk.window_id.as_deref())
        {
            WalkWindow::Keep => {}
            WalkWindow::Reuse(id) => {
                let prepared = self
                    .devices
                    .windows
                    .iter()
                    .find(|window| window.id.to_string() == id)
                    .cloned();
                match prepared {
                    Some(window) => {
                        self.selected_window = Some(window);
                        self.target = Some(TargetType::Window);
                        self.walk.notice = None;
                    }
                    None => self.set_ux_walk(cx),
                }
            }
            WalkWindow::Open => self.set_ux_walk(cx),
        }
    }

    /// The Diatribe shortcut: a diatribe right now. The walk mode's remembered choice, the
    /// recorder's mode and any prepared Chrome window stay as they were.
    pub(crate) fn record_diatribe_now(&mut self, cx: &mut Context<Self>) {
        self.start_diatribe(DiatribeStart::OneShot, None, cx);
    }

    pub(super) fn walk_browser_closed(&mut self) {
        let Some(id) = self.walk.window_id.as_deref() else {
            return;
        };
        if crate::ux_walk_browser::window_is_owned(id) {
            return;
        }
        if self
            .selected_window
            .as_ref()
            .is_some_and(|window| window.id.to_string() == id)
        {
            self.selected_window = None;
            if self.walk.selected {
                self.walk.notice = Some(
                    fork_brand::mode_text(
                        "The Chrome window closed with the %noun%. Use New Chrome window for the next one.",
                    )
                    .into(),
                );
            }
        }
        self.walk.window_id = None;
    }

    pub(super) fn choose_mode_choice(&mut self, choice: ModeChoice, cx: &mut Context<Self>) {
        if self.is_preparing_recording()
            || self.session.read(cx).editor_recording_target().is_some()
        {
            return;
        }
        if let Some(mode) = choice.capture_mode() {
            self.set_mode(mode, cx);
            cx.defer(app_windows::refresh_target_overlays);
        } else {
            self.clear_mode_hover();
            cx.notify();
            self.set_ux_walk(cx);
        }
    }

    /// What the recorder's own Start does for the selected walk. False when a walk still needs
    /// its target picked.
    pub(crate) fn start_selected_walk(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.diatribe_selected(cx) {
            self.start_diatribe(DiatribeStart::Chosen, None, cx);
        } else if self.armed_target().is_some() {
            self.start_recording(window, cx);
        } else {
            return false;
        }
        true
    }

    fn diatribe_blocked(&self, cx: &gpui::App) -> bool {
        self.session.read(cx).phase != Phase::Idle
            || self.is_preparing_recording()
            || self.session.read(cx).editor_recording_target().is_some()
    }

    /// A diatribe: an Instant recording of the chosen target (else the display under the
    /// pointer) with the selected microphone (else the system default), no camera, and system
    /// audio only when it is on.
    pub(super) fn start_diatribe(
        &mut self,
        start: DiatribeStart,
        target: Option<(ScreenCaptureTarget, Vec<scap_targets::WindowId>)>,
        cx: &mut Context<Self>,
    ) {
        self.start_diatribe_request(start, target, crate::ux_walk::diatribe_request(), cx);
    }

    /// A diatribe for this request: the recorder's own, or one another app asked for.
    fn start_diatribe_request(
        &mut self,
        start: DiatribeStart,
        target: Option<(ScreenCaptureTarget, Vec<scap_targets::WindowId>)>,
        request: Result<Request, String>,
        cx: &mut Context<Self>,
    ) {
        if self.diatribe_blocked(cx) {
            return;
        }
        let request = match request {
            // The Diatribe choice records into the recorder's picked project; the shortcut
            // (and an outside caller) takes the last-used project, else the default, without
            // asking.
            Ok(mut request) => {
                request.project = match start {
                    DiatribeStart::Chosen => self.walk.project.clone(),
                    DiatribeStart::OneShot => crate::ux_walk_projects::recording_project(),
                };
                request
            }
            Err(error) => {
                self.session.update(cx, |session, cx| {
                    session.error = Some(error);
                    cx.notify();
                });
                cx.defer(app_windows::show_main_window);
                return;
            }
        };
        cx.defer(app_windows::dismiss_target_overlays);
        self.walk.awaiting_devices = true;
        self.walk.outside = request.external.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let listed = Self::devices_listed(&this, request.external.as_deref(), cx).await;
            let Ok(Some(selected)) = this.update(cx, |this, cx| {
                this.walk.awaiting_devices = false;
                cx.notify();
                let caller = request.external.as_deref();
                if external::called_off(caller) {
                    this.outside_prepared(caller);
                    return None;
                }
                if !listed {
                    this.outside_prepared(caller);
                    let error = devices_late();
                    external::fail(caller, &error);
                    this.session.update(cx, |session, cx| {
                        session.error = Some(error);
                        cx.notify();
                    });
                    cx.defer(app_windows::show_main_window);
                    return None;
                }
                Some(this.microphone.as_ref().map(|mic| mic.name.clone()))
            }) else {
                return;
            };
            let microphone = match selected {
                Some(name) => Some((name, true)),
                None => cx
                    .background_executor()
                    .spawn(async {
                        cap_recording::feeds::microphone::MicrophoneFeed::default_device()
                            .map(|(name, _, _)| name)
                    })
                    .await
                    .map(|name| (name, false)),
            };
            this.update(cx, |this, cx| {
                this.begin_diatribe(start, request, microphone, target, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Until the devices are listed the recorder does not know which microphone was chosen, and
    /// starts nothing. An outside walk that was called off waits no longer.
    async fn devices_listed(
        this: &gpui::WeakEntity<Self>,
        outside: Option<&str>,
        cx: &mut gpui::AsyncApp,
    ) -> bool {
        until(super::LINK_START_DEVICE_WAIT, cx, |cx| {
            external::called_off(outside)
                || this
                    .update(cx, |this, _| !this.devices_pending())
                    .unwrap_or(true)
        })
        .await
    }

    /// The look-ups for this outside walk are over, whatever they found.
    fn outside_prepared(&mut self, id: Option<&str>) {
        self.walk.outside.take_if(|walk| Some(walk.as_str()) == id);
    }

    /// Whether the recorder still prepares this outside walk or asks the person about it.
    pub(crate) fn prepares_outside(&self, id: &str) -> bool {
        self.walk.outside.as_deref() == Some(id) || self.asks_for_outside(id)
    }

    fn asks_for_outside(&self, id: &str) -> bool {
        self.deep_link_start
            .as_ref()
            .and_then(RecordingStartPermit::outside)
            == Some(id)
    }

    /// Takes back the question or the check of this outside walk. Anybody else's stays.
    pub(crate) fn cancel_outside_start(&mut self, id: &str) {
        if self.asks_for_outside(id) {
            self.cancel_deep_link_start();
        }
    }

    /// The title of the question before a recording without a microphone.
    pub(crate) fn microphone_question(&self, selected: Option<&str>) -> &'static str {
        microphone_question(selected, &self.devices.microphones)
    }

    fn begin_diatribe(
        &mut self,
        start: DiatribeStart,
        request: Request,
        microphone: Option<(String, bool)>,
        target: Option<(ScreenCaptureTarget, Vec<scap_targets::WindowId>)>,
        cx: &mut Context<Self>,
    ) {
        self.outside_prepared(request.external.as_deref());
        if self.diatribe_blocked(cx) || external::called_off(request.external.as_deref()) {
            return;
        }
        let Some((microphone, selected)) = microphone else {
            crate::ux_walk::external::fail(
                request.external.as_deref(),
                "A diatribe needs a microphone. Connect one or choose it in the recorder.",
            );
            self.session.update(cx, |session, cx| {
                session.error = Some(
                    "A diatribe needs a microphone. Connect one or choose it in the recorder, then try again."
                        .into(),
                );
                cx.notify();
            });
            cx.defer(app_windows::show_main_window);
            return;
        };
        let (target, mut excluded_windows) = target.unwrap_or_else(|| {
            let display = scap_targets::Display::get_containing_cursor()
                .unwrap_or_else(scap_targets::Display::primary);
            (
                ScreenCaptureTarget::Display { id: display.id() },
                Vec::new(),
            )
        });
        let (mic_feed, mic_meter, mut input_readiness, device_settings) = {
            let feeds = crate::feeds::Feeds::global(cx).read(cx);
            (
                feeds.mic_actor(),
                feeds.mic_meter(),
                feeds.input_readiness(),
                feeds.requested_device_settings(),
            )
        };
        input_readiness.camera = None;
        if !selected {
            // The app's feed and its readiness belong to the selected microphone, not this one.
            input_readiness.microphone = None;
        }
        // An open camera bubble would land in an Instant frame; a diatribe has no camera.
        excluded_windows.extend(
            app_windows::camera_window_number(cx)
                .and_then(|number| number.to_string().parse().ok()),
        );
        if start.closes_walk_window() {
            self.walk.opening = false;
            self.walk.generation = self.walk.generation.wrapping_add(1);
            crate::ux_walk_browser::close_prepared();
            self.walk_browser_closed();
            self.walk.notice = None;
        }
        let config = crate::recording::StartConfig {
            ux_walk: Some(request),
            mode: crate::recording::RecordingMode::Instant,
            instant_account: crate::recording::RecordingMode::Instant.instant_account(),
            instant_resolution_choice: None,
            target,
            device_settings,
            input_readiness,
            microphone: Some(microphone),
            camera: None,
            camera_picture: None,
            system_audio: self.system_audio,
            excluded_windows,
            camera_feed: None,
            mic_feed: mic_feed.filter(|_| selected),
            mic_meter,
            #[cfg(target_os = "linux")]
            linux_instant_camera: None,
            #[cfg(target_os = "linux")]
            linux_instant_picture: None,
            start_gate: None,
        };
        self.start_recording_config(config, cx);
    }

    /// A walk or diatribe another app asked for (`start_walk` deep link). It records exactly
    /// like one started here, and reports each step to `ux_walk::external`. The recorder's own
    /// walk mode and choices are left as they were.
    pub(crate) fn start_external_walk(
        &mut self,
        permission: external::Permission,
        mode: external::Mode,
        topic: String,
        url: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let prepared = self
            .external_walk_page(mode, url.as_deref(), cx)
            .and_then(|_| crate::ux_walk::request(&topic));
        let mut request = match prepared {
            Ok(request) => request,
            Err(error) => {
                permission.failed(&error);
                return Err(error);
            }
        };
        let url = url
            .map(|url| url.trim().to_string())
            .filter(|url| !url.is_empty());
        let id = permission.begin(&request.topic)?;
        request.external = Some(id.clone());
        // An outside caller doesn't pick a project: it records into the last-used one.
        request.project = crate::ux_walk_projects::recording_project();
        self.watch_external_start(id.clone(), cx);
        match mode {
            external::Mode::Diatribe => {
                request.kind = crate::ux_walk_journal::Kind::Diatribe;
                request.url.clear();
                self.start_diatribe_request(DiatribeStart::OneShot, None, Ok(request), cx);
            }
            external::Mode::Walk => {
                if let Some(url) = &url {
                    request.url = url.clone();
                }
                self.walk.opening = true;
                self.walk.outside = Some(id.clone());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let walk = id.clone();
                    let opened =
                        cx.background_executor()
                            .spawn(async move {
                                crate::ux_walk_browser::open(url.as_deref(), Some(&walk))
                            })
                            .await;
                    let listed = Self::devices_listed(&this, Some(&id), cx).await;
                    let started = this.update(cx, |this, cx| {
                        this.external_walk_opened(request, opened, listed, cx)
                    });
                    if let Err(error) =
                        started.unwrap_or_else(|_| Err(format!("{} closed.", fork_brand::APP_NAME)))
                    {
                        cx.update(|cx| stop::call_off(&id, &error, cx));
                    }
                })
                .detach();
            }
        }
        Ok(())
    }

    /// Records the walk in the Chrome window that was opened for it. On an error nobody uses that
    /// window, and the walk is called off.
    fn external_walk_opened(
        &mut self,
        request: Request,
        opened: Result<crate::devices::WindowOption, String>,
        listed: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.walk.opening = false;
        self.outside_prepared(request.external.as_deref());
        cx.notify();
        let window = opened?;
        if external::called_off(request.external.as_deref()) {
            return Err(stop::STOPPED.into());
        }
        if !listed {
            return Err(devices_late());
        }
        if self.diatribe_blocked(cx) {
            return Err("Another recording started before the walk could begin.".into());
        }
        self.record_external_walk(request, window, cx);
        Ok(())
    }

    /// The page an outside start would open, none for a diatribe, or why it cannot start now.
    pub(crate) fn external_walk_page(
        &self,
        mode: external::Mode,
        url: Option<&str>,
        cx: &gpui::App,
    ) -> Result<Option<reqwest::Url>, String> {
        let web_page = |url: &str| {
            reqwest::Url::parse(url)
                .ok()
                .filter(|page| matches!(page.scheme(), "http" | "https"))
                .ok_or_else(|| format!("Use an http or https start page, not {url}."))
        };
        let named = url
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(web_page)
            .transpose()?;
        if let Some(reason) = external_start_blocked(
            self.deep_link_start.as_ref(),
            self.diatribe_blocked(cx) || self.walk.opening,
        ) {
            return Err(reason);
        }
        match mode {
            external::Mode::Diatribe => Ok(None),
            external::Mode::Walk if named.is_some() => Ok(named),
            external::Mode::Walk => {
                web_page(crate::ux_walk::text(&crate::ux_walk::load()?, "url")).map(Some)
            }
        }
    }

    /// The microphone and camera an outside start records with, as the person knows them.
    pub(crate) fn external_walk_inputs(
        &self,
        mode: external::Mode,
    ) -> (Option<String>, Option<String>) {
        let microphone = self.microphone.as_ref().map(|mic| mic.name.clone());
        match mode {
            external::Mode::Walk => (
                microphone,
                self.camera
                    .as_ref()
                    .map(|camera| super::camera_label(&camera.label)),
            ),
            external::Mode::Diatribe => (
                Some(microphone.unwrap_or_else(|| "system default".into())),
                None,
            ),
        }
    }

    /// The walk half of an outside start: a Studio recording of the walk's own Chrome window,
    /// with the recorder's microphone and camera, as the Record button would start it.
    fn record_external_walk(
        &mut self,
        request: Request,
        window: crate::devices::WindowOption,
        cx: &mut Context<Self>,
    ) {
        let (camera_feed, mic_feed, mic_meter, input_readiness, device_settings, camera_picture) = {
            let feeds = crate::feeds::Feeds::global(cx);
            feeds.update(cx, |feeds, cx| feeds.resume_camera_preview(cx));
            let feeds = feeds.read(cx);
            (
                feeds.camera_actor(),
                feeds.mic_actor(),
                feeds.mic_meter(),
                feeds.input_readiness(),
                feeds.requested_device_settings(),
                feeds
                    .camera_picture
                    .as_ref()
                    .map(|picture| picture.path.clone()),
            )
        };
        self.devices.windows.retain(|known| known.id != window.id);
        self.devices.windows.push(window.clone());
        let config = crate::recording::StartConfig {
            ux_walk: Some(request),
            mode: crate::recording::RecordingMode::Studio,
            instant_account: None,
            instant_resolution_choice: None,
            target: ScreenCaptureTarget::Window { id: window.id },
            device_settings,
            input_readiness,
            microphone: self.microphone.as_ref().map(|mic| mic.name.clone()),
            camera: self.camera_id.clone(),
            camera_picture,
            system_audio: self.system_audio,
            excluded_windows: Vec::new(),
            camera_feed,
            mic_feed,
            mic_meter,
            #[cfg(target_os = "linux")]
            linux_instant_camera: None,
            #[cfg(target_os = "linux")]
            linux_instant_picture: None,
            start_gate: None,
        };
        self.start_recording_config(config, cx);
    }

    /// An outside start that never reaches the recording (devices busy, a dismissed prompt,
    /// a failed start) would otherwise stay "starting" forever: once neither the session nor the
    /// recorder has it any more, it is called off with the recorder's error.
    fn watch_external_start(&mut self, id: String, cx: &mut Context<Self>) {
        // An error already showing belongs to an earlier recording, not this start.
        let earlier = self.session.read(cx).error.clone();
        cx.spawn(async move |this, cx| {
            let mut idle_checks = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if external::read(&id)
                    .is_none_or(|status| status.state != external::State::Starting)
                {
                    return;
                }
                let Ok(idle) = this.update(cx, |this, cx| {
                    let session = this.session.read(cx);
                    (!session.holds_walk(&id) && !this.prepares_outside(&id)).then(|| {
                        session
                            .error
                            .clone()
                            .filter(|error| Some(error) != earlier.as_ref())
                    })
                }) else {
                    external::fail(
                        Some(&id),
                        &format!(
                            "{} closed before the recording started.",
                            fork_brand::APP_NAME
                        ),
                    );
                    return;
                };
                idle_checks = if idle.is_some() { idle_checks + 1 } else { 0 };
                if idle_checks >= 6 {
                    let error = idle.flatten().unwrap_or_else(|| {
                        format!(
                            "{app} could not start the recording. Open {app} to see why.",
                            app = fork_brand::APP_NAME
                        )
                    });
                    cx.update(|cx| stop::call_off(&id, &error, cx));
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn walk_deselect(&mut self, cx: &mut Context<Self>) {
        self.walk.selected = false;
        self.walk.generation = self.walk.generation.wrapping_add(1);
        self.walk.notice = None;
        crate::store::set_ux_walk_selected(false);
        if !self.walk.replacing_window && self.session.read(cx).phase == Phase::Idle {
            crate::ux_walk_browser::close_prepared();
            self.walk_browser_closed();
        }
    }

    /// Whether the recorder offers "Notes & action items" for its next recording.
    fn notes_offered(&self, cx: &gpui::App) -> bool {
        self.notes_offered_for(self.mode_choice(cx), cx)
    }

    fn notes_on(&self, cx: &gpui::App) -> bool {
        self.notes_offered(cx) && notes::wanted(self.walk.notes_default, self.walk.notes_choice)
    }

    fn notes_offered_for(&self, choice: ModeChoice, cx: &gpui::App) -> bool {
        cfg!(all(target_os = "macos", feature = "ux-walk"))
            && notes::applies(
                choice,
                self.session.read(cx).editor_recording_target().is_some(),
            )
    }

    /// The notes request riding on an ordinary recording, when its switch is on. A notes
    /// folder that cannot be prepared never stops the recording; it records without notes, and
    /// no rule deletes it.
    fn notes_start_request(
        &mut self,
        editor_flow: bool,
        choice: ModeChoice,
        cx: &mut Context<Self>,
    ) -> Option<Request> {
        if editor_flow
            || !self.notes_offered_for(choice, cx)
            || !notes::wanted(self.walk.notes_default, self.walk.notes_choice)
        {
            return None;
        }
        // The flip covers this one recording; the next one starts from the default again.
        self.walk.notes_choice = None;
        let (mut request, missing) = notes::start_request();
        request.project = self.walk.project.clone();
        if let Some(error) = missing {
            self.walk.notice = Some(format!("Recording without notes: {error}"));
        }
        Some(request)
    }

    pub(super) fn ux_walk_start_request(
        &mut self,
        editor_flow: bool,
        requested: Option<Mode>,
        cx: &mut Context<Self>,
    ) -> Result<Option<Request>, ()> {
        let choice = requested.map_or_else(|| self.mode_choice(cx), ModeChoice::Capture);
        if choice != ModeChoice::UxWalk || editor_flow {
            return Ok(self.notes_start_request(editor_flow, choice, cx));
        }
        match crate::ux_walk::request(self.walk.topic.read(cx).text()) {
            Ok(mut request) => {
                request.project = self.walk.project.clone();
                let settings = crate::ux_walk::load().unwrap_or_default();
                if crate::ux_walk::enabled(&settings, "askSpeakers") {
                    request.speakers = self
                        .walk
                        .speakers
                        .read(cx)
                        .text()
                        .split(',')
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_string)
                        .collect();
                }
                Ok(Some(request))
            }
            Err(error) => {
                self.session.update(cx, |session, cx| {
                    session.error = Some(error);
                    cx.notify();
                });
                Err(())
            }
        }
    }

    fn project_label(&self) -> String {
        self.walk
            .project
            .as_deref()
            .and_then(|id| {
                self.walk
                    .projects
                    .iter()
                    .find(|(known, _)| known == id)
                    .map(|(_, name)| name.clone())
            })
            .unwrap_or_else(|| crate::ux_walk_projects::NO_PROJECT.into())
    }

    fn project_items(&self) -> Vec<ui::MenuItem> {
        std::iter::once(ui::MenuItem::new(
            crate::ux_walk_projects::NO_PROJECT,
            self.walk.project.is_none(),
        ))
        .chain(self.walk.projects.iter().map(|(id, name)| {
            ui::MenuItem::new(
                name.clone(),
                self.walk.project.as_deref() == Some(id.as_str()),
            )
        }))
        .collect()
    }

    fn choose_project(&mut self, index: usize, cx: &mut Context<Self>) {
        self.walk.project_menu = None;
        let project = match index {
            0 => None,
            index => match self.walk.projects.get(index - 1) {
                Some((id, _)) => Some(id.clone()),
                None => return,
            },
        };
        crate::ux_walk_projects::remember(project.as_deref());
        self.walk.project = project;
        cx.notify();
    }

    /// A compact project dropdown for the next recording; absent until a project exists.
    fn project_picker(&self, id: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.walk.projects.is_empty() {
            return None;
        }
        let theme = self.theme;
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.gray_10)
                        .child("Project"),
                )
                .child(
                    ui::Select::settings(&theme, id, self.project_label()).on_open(cx.listener(
                        |this, bounds: &gpui::Bounds<gpui::Pixels>, _, cx| {
                            let items = this.project_items();
                            this.walk.project_menu = Some(ui::MenuState::anchored(*bounds, &items));
                            cx.notify();
                        },
                    )),
                )
                .into_any_element(),
        )
    }

    /// The project dropdown's open menu, drawn over the whole recorder.
    pub(super) fn ux_walk_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.walk.project_menu.as_ref()?;
        Some(
            ui::Menu::plain(
                &self.theme,
                "ux-walk-project-menu",
                self.project_items(),
                state,
            )
            .on_select(cx.listener(|this, index: &usize, _, cx| {
                this.choose_project(*index, cx);
            }))
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.walk.project_menu = None;
                cx.notify();
            }))
            .into_any_element(),
        )
    }

    /// The "Notes & action items" switch for an ordinary recording, and how the latest
    /// recording's notes are coming along.
    fn notes_setup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offered = self.notes_offered(cx);
        let status = self.session.read(cx).walk.notes_status.clone();
        if !offered && status.is_none() {
            return None;
        }
        let theme = self.theme;
        let on = notes::wanted(self.walk.notes_default, self.walk.notes_choice);
        let muted = |text: String| {
            div()
                .text_size(px(11.))
                .text_color(theme.gray_10)
                .child(text)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .when(offered, |this| {
                    this.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(div().text_size(px(12.)).child(notes::NAME))
                                    .child(muted(
                                        "After you stop, transcribe this recording and list its decisions and action items. The recording itself is unchanged."
                                            .into(),
                                    )),
                            )
                            .child(
                                ui::Toggle::glass(&theme, "recording-notes-toggle", on)
                                    .label(notes::NAME)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.walk.notes_choice = Some(!on);
                                        cx.notify();
                                    })),
                            ),
                    )
                })
                .when_some(
                    self.project_picker("recording-notes-project", cx)
                        .filter(|_| offered && on),
                    |this, picker| this.child(picker),
                )
                .when_some(
                    self.walk.key_warning.clone().filter(|_| offered && on),
                    |this, warning| {
                        this.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.amber_11)
                                .child(warning),
                        )
                    },
                )
                .when_some(status, |this, status| {
                    let file = status.file.clone();
                    let viewable = status.viewable();
                    this.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(muted(status.message())))
                            .when(viewable, |this| {
                                this.child(
                                    ui::Button::body(
                                        &theme,
                                        "recording-notes-view",
                                        ui::ButtonVariant::Gray,
                                        ui::ButtonSize::Sm,
                                    )
                                    .label("View notes")
                                    .on_click(move |_, _, cx| {
                                        let file = file.clone();
                                        cx.defer(move |cx| {
                                            crate::ux_walk_window::open_saved(file, cx)
                                        });
                                    }),
                                )
                            }),
                    )
                })
                .into_any_element(),
        )
    }

    pub(super) fn ux_walk_setup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let selected = self.mode_choice(cx) == ModeChoice::UxWalk;
        if !selected && let Some(notes) = self.notes_setup(cx) {
            return Some(match self.walk.notice.clone() {
                Some(notice) => div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(notes)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(self.theme.gray_10)
                            .child(notice),
                    )
                    .into_any_element(),
                None => notes,
            });
        }
        let recent_diatribe = self
            .session
            .read(cx)
            .walk
            .journal
            .as_ref()
            .filter(|_| selected)
            .map(|journal| journal.request.is_diatribe());
        let diatribe = selected && self.walk.diatribe;
        if !selected && self.walk.notice.is_none() {
            return None;
        }
        let theme = self.theme;
        let label = |text: &'static str| {
            div()
                .text_size(px(11.))
                .text_color(theme.gray_10)
                .child(text)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(selected, |this| this.child(self.walk_choice(cx)))
                .when(diatribe, |this| {
                    this.children(self.project_picker("ux-walk-diatribe-project", cx))
                })
                .when(selected && !diatribe, |this| {
                    this.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(label("Topic"))
                            .child(ui::TextInput::settings(
                                &theme,
                                "ux-walk-topic",
                                &self.walk.topic,
                            ))
                            .when(
                                crate::ux_walk::load().is_ok_and(|settings| {
                                    crate::ux_walk::enabled(&settings, "askSpeakers")
                                }),
                                |this| {
                                    this.child(label("Who is speaking?")).child(
                                        ui::TextInput::settings(
                                            &theme,
                                            "ux-walk-speakers",
                                            &self.walk.speakers,
                                        ),
                                    )
                                },
                            )
                            .children(self.project_picker("ux-walk-project", cx))
                            .child(
                                ui::Button::body(
                                    &theme,
                                    "ux-walk-open-start",
                                    ui::ButtonVariant::Gray,
                                    ui::ButtonSize::Sm,
                                )
                                .label("New Chrome window ↗")
                                .on_click(cx.listener(|this, _, _, cx| this.set_ux_walk(cx))),
                            ),
                    )
                })
                .when_some(
                    self.walk.key_warning.clone().filter(|_| selected),
                    |this, warning| {
                        this.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.amber_11)
                                .child(warning),
                        )
                    },
                )
                .when_some(recent_diatribe, |this, recent_diatribe| {
                    this.child(
                        ui::Button::body(
                            &theme,
                            "ux-walk-recent",
                            ui::ButtonVariant::Gray,
                            ui::ButtonSize::Sm,
                        )
                        .label(if recent_diatribe {
                            "Open recent diatribe"
                        } else {
                            fork_brand::mode_text_static("Open recent %noun%")
                        })
                        .on_click(|_, _, cx| cx.defer(crate::ux_walk_window::open)),
                    )
                })
                .when_some(self.walk.notice.clone(), |this, notice| {
                    this.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.gray_10)
                            .child(notice),
                    )
                })
                .into_any_element(),
        )
    }

    /// The walk mode's one choice: a walk with its browser evidence, or a voice-only diatribe.
    fn walk_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let diatribe = self.walk.diatribe;
        // gray_11 measures about 3.5:1 on the recorder's glass; this keeps both lines above 4.5:1.
        let secondary = Theme::with_alpha(theme.gray_12, 0.85);
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(4.))
            .child(
                ui::SegmentedControl::settings(
                    &theme,
                    "ux-walk-choice",
                    vec![
                        ui::SegmentOption::new(fork_brand::APP_NAME, !diatribe),
                        ui::SegmentOption::new(crate::mode_choice::DIATRIBE_NAME, diatribe),
                    ],
                )
                .item_height(px(22.))
                .text_size(px(11.))
                .idle_text(secondary)
                .on_select(cx.listener(|this, index: &usize, _, cx| {
                    this.set_walk_diatribe(*index == 1, cx);
                })),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(secondary)
                    .child(if diatribe {
                        "Records your voice and the screen under your pointer. No browser."
                    } else {
                        "Records a fresh Chrome window with its clicks, console and failed requests."
                    }),
            )
            .into_any_element()
    }

    pub(super) fn ux_walk_start_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.panel.is_some() || self.mode_choice(cx) != ModeChoice::UxWalk {
            return None;
        }
        if self.walk.diatribe {
            let theme = self.theme;
            let shortcut =
                crate::hotkeys::accelerator_keys(crate::hotkeys::HotkeyAction::RecordDiatribe, cx);
            return Some(
                div()
                    .id("ux-walk-start-diatribe")
                    .w_full()
                    .child(
                        ui::Button::plain(
                            &theme,
                            "ux-walk-start-recording",
                            ui::ButtonVariant::Blue,
                            ui::ButtonSize::Lg,
                        )
                        .icon(crate::mode_choice::DIATRIBE_ICON)
                        .label("Start Recording")
                        .full_width()
                        .disabled(
                            self.is_preparing_recording()
                                || !self.diatribe_microphone().can_start(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_diatribe(DiatribeStart::Chosen, None, cx)
                        })),
                    )
                    .when_some(shortcut, |this, keys| {
                        this.tooltip(move |_, cx| {
                            ui::Tooltip::new(&theme, "Start a diatribe")
                                .keys(keys.clone())
                                .view(cx)
                        })
                    })
                    .into_any_element(),
            );
        }
        Some(
            ui::Button::plain(
                &self.theme,
                "ux-walk-start-recording",
                ui::ButtonVariant::Blue,
                ui::ButtonSize::Lg,
            )
            .icon("icons/ux-walk.svg")
            .label(if self.walk.opening {
                "Opening Chrome window…"
            } else {
                "Start Recording"
            })
            .full_width()
            .disabled(self.is_preparing_recording() || self.armed_target().is_none())
            .on_click(cx.listener(|this, _, window, cx| this.start_recording(window, cx)))
            .into_any_element(),
        )
    }
}

/// Tells the app that asked for this walk what the recorder wants to know before it starts.
pub(super) fn asks(config: &crate::recording::StartConfig, question: Option<&str>) {
    external::update(outside_caller(config), |status| status.asks(question));
}

/// Low storage is a question only while the recording can start. On a full disk nothing the person
/// answers starts it, so it fails at once and with the reason.
pub(super) fn asks_about_storage(
    config: &crate::recording::StartConfig,
    can_start: bool,
    detail: &str,
    cx: &mut gpui::App,
) {
    if can_start {
        asks(config, Some(crate::i18n::tr::main::storage::title()));
    } else if let Some(id) = outside_caller(config) {
        stop::call_off(id, detail, cx);
    }
}

/// The person went back instead of answering. Does nothing once the start has failed.
pub(super) fn called_off(config: &crate::recording::StartConfig, cx: &mut gpui::App) {
    if let Some(id) = outside_caller(config) {
        stop::call_off(id, "You chose not to start it.", cx);
    }
}

pub(super) fn outside_caller(config: &crate::recording::StartConfig) -> Option<&str> {
    config.ux_walk.as_ref()?.external.as_deref()
}

/// Why a recording would go without a microphone. Upstream says "detected" in every case.
fn microphone_question(
    selected: Option<&str>,
    microphones: &[crate::devices::MicrophoneOption],
) -> &'static str {
    match selected {
        _ if microphones.is_empty() => crate::i18n::tr::main::mic_warning::title(),
        None => "No microphone selected",
        Some(_) => "Your microphone is not connected",
    }
}

fn devices_late() -> String {
    format!(
        "{app} is still looking for your microphones and cameras, so it did not start. Wait a moment, then try again.",
        app = fork_brand::APP_NAME
    )
}

const DEVICE_POLL: Duration = Duration::from_millis(100);

/// Asks `ready` again and again for as long as `limit`, and says whether it ever was.
async fn until(
    limit: Duration,
    cx: &mut gpui::AsyncApp,
    mut ready: impl FnMut(&mut gpui::AsyncApp) -> bool,
) -> bool {
    let mut left = limit;
    while !ready(cx) {
        let Some(rest) = left.checked_sub(DEVICE_POLL) else {
            return false;
        };
        left = rest;
        cx.background_executor().timer(DEVICE_POLL).await;
    }
    true
}

/// Why an outside start cannot begin now. A link's question holds the recorder like a recording
/// does, but nothing is being recorded yet.
fn external_start_blocked(start: Option<&RecordingStartPermit>, busy: bool) -> Option<String> {
    if start.is_some_and(|start| start.0.asking.get()) {
        return Some(format!(
            "{} is already asking about another recording. Answer that first, then try again.",
            fork_brand::APP_NAME
        ));
    }
    busy.then(|| "Another recording is in progress. Finish it, then try again.".into())
}

#[cfg(test)]
mod notes_tests;
#[cfg(all(test, target_os = "macos"))]
mod stop_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::MicrophoneOption;

    #[test]
    fn an_outside_start_is_told_whether_a_question_or_a_recording_is_in_the_way() {
        let permit = RecordingStartPermit::prepare(Phase::Idle, false, false).unwrap();
        let blocked = |busy| external_start_blocked(Some(&permit), busy).unwrap_or_default();
        permit.ask();
        let question = blocked(true);
        assert!(question.contains("already asking"), "{question}");
        assert!(!question.contains("in progress"), "{question}");
        permit.answered();
        assert!(blocked(true).contains("Another recording is in progress"));
        assert_eq!(blocked(false), "");
        assert!(external_start_blocked(None, true).is_some());
    }

    fn microphone(name: &str) -> MicrophoneOption {
        MicrophoneOption {
            name: name.into(),
            sample_rate: None,
            channels: None,
        }
    }

    #[test]
    fn switching_to_diatribe_keeps_the_prepared_window_and_switching_back_reuses_it() {
        for opening in [false, true] {
            for prepared in [None, Some("41")] {
                assert_eq!(
                    walk_window_after_choice(true, opening, prepared),
                    WalkWindow::Keep
                );
            }
        }
        assert_eq!(
            walk_window_after_choice(false, false, Some("41")),
            WalkWindow::Reuse("41".into())
        );
        assert_eq!(
            walk_window_after_choice(false, true, None),
            WalkWindow::Keep
        );
        assert_eq!(
            walk_window_after_choice(false, false, None),
            WalkWindow::Open
        );
    }

    #[test]
    fn only_a_diatribe_from_the_choice_closes_the_walk_window() {
        assert!(DiatribeStart::Chosen.closes_walk_window());
        assert!(!DiatribeStart::OneShot.closes_walk_window());
    }

    #[test]
    fn the_microphone_question_says_what_is_missing() {
        let detected = crate::i18n::tr::main::mic_warning::title();
        let connected = [microphone("USB Mic")];
        assert_eq!(microphone_question(None, &[]), detected);
        assert_eq!(microphone_question(Some("AirPods"), &[]), detected);
        assert_eq!(
            microphone_question(None, &connected),
            "No microphone selected"
        );
        assert_eq!(
            microphone_question(Some("AirPods"), &connected),
            "Your microphone is not connected"
        );
    }

    #[gpui::test]
    async fn a_start_waits_for_the_device_list_within_a_limit(cx: &mut gpui::TestAppContext) {
        let wait = |cx: &mut gpui::TestAppContext, listed_after: usize| {
            let asked = std::rc::Rc::new(std::cell::Cell::new(0));
            let result = cx.spawn(async move |mut cx| {
                until(Duration::from_secs(1), &mut cx, |_| {
                    asked.set(asked.get() + 1);
                    asked.get() > listed_after
                })
                .await
            });
            for _ in 0..20 {
                cx.executor().advance_clock(DEVICE_POLL);
                cx.run_until_parked();
            }
            result
        };
        assert!(wait(cx, 0).await);
        assert!(wait(cx, 5).await);
        assert!(!wait(cx, usize::MAX).await);
    }

    /// The recorder window with its devices listed, no microphone wanted, and settings of its own.
    pub(super) struct Recorder {
        window: gpui::WindowHandle<MainWindow>,
        pub(super) settings: tempfile::TempDir,
    }

    impl Recorder {
        pub(super) fn open(cx: &mut gpui::TestAppContext) -> Self {
            let settings = tempfile::tempdir().unwrap();
            crate::ux_walk_preferences::TEST_CONFIG_DIRECTORY
                .set(Some(settings.path().join("ux-walk")));
            crate::store::set_test_tauri_store_path(Some(settings.path().join("store")));
            crate::store::set_recording_microphone_off(true);
            let session = cx.update(|cx| {
                crate::sign_in::SignIn::init(cx);
                crate::media_access::MediaAccess::init(cx);
                crate::feeds::Feeds::init(cx);
                crate::target_overlay::TargetSelect::init(cx);
                crate::session::RecordingSession::init(cx)
            });
            let window = cx.add_window(|window, cx| MainWindow::new(session, window, cx));
            cx.update(|cx| app_windows::register_windows(window, cx));
            let recorder = Self { window, settings };
            recorder.update(cx, |recorder, _| {
                recorder.enumerating = false;
                recorder.pending_device_restore = Default::default();
            });
            // What starting up still wants to save goes to this recorder's own settings.
            cx.run_until_parked();
            recorder
        }

        pub(super) fn update<R>(
            &self,
            cx: &mut gpui::TestAppContext,
            change: impl FnOnce(&mut MainWindow, &mut Context<MainWindow>) -> R,
        ) -> R {
            self.window
                .update(cx, |recorder, _, cx| change(recorder, cx))
                .unwrap()
        }

        /// A walk another app asked for, whose Chrome window has just opened.
        pub(super) fn walk(&self, id: &str) -> (Request, crate::devices::WindowOption) {
            let status = external::Status::starting(id, external::Mode::Walk, "Pricing");
            external::write_in(&external::directory(), &status).unwrap();
            let request = Request {
                directory: self.settings.path().join("walk"),
                topic: "Pricing".into(),
                url: "https://example.com".into(),
                speakers: Vec::new(),
                kind: crate::ux_walk_journal::Kind::Walk,
                project: None,
                external: Some(id.into()),
            };
            let window = crate::devices::WindowOption {
                id: "41".parse().unwrap(),
                label: "Pricing".into(),
                app: "Google Chrome".into(),
                size: None,
                position: None,
                refresh_rate: None,
            };
            (request, window)
        }
    }

    impl Drop for Recorder {
        fn drop(&mut self) {
            crate::recording::TEST_AVAILABLE_BYTES.set(None);
            crate::ux_walk_preferences::TEST_CONFIG_DIRECTORY.set(None);
            crate::store::set_test_tauri_store_path(None);
        }
    }

    #[gpui::test]
    fn a_walk_stopped_while_chrome_opens_is_not_recorded(cx: &mut gpui::TestAppContext) {
        let recorder = Recorder::open(cx);
        let (request, window) = recorder.walk("stopped");
        external::fail(Some("stopped"), "Stopped before it started.");
        recorder.update(cx, |recorder, cx| {
            recorder.walk.opening = true;
            let result = recorder.external_walk_opened(request, Ok(window), true, cx);
            assert!(result.is_err(), "the unused window is closed on an error");
            assert!(!recorder.is_preparing_recording());
        });
    }

    #[gpui::test]
    fn a_diatribe_stopped_before_its_microphone_is_known_is_not_recorded(
        cx: &mut gpui::TestAppContext,
    ) {
        let recorder = Recorder::open(cx);
        let (request, _) = recorder.walk("stopped");
        external::fail(Some("stopped"), "Stopped before it started.");
        recorder.update(cx, |recorder, cx| {
            let microphone = Some(("Microphone".to_string(), false));
            recorder.begin_diatribe(DiatribeStart::OneShot, request, microphone, None, cx);
            assert!(!recorder.is_preparing_recording());
        });
    }

    #[gpui::test]
    fn a_full_disk_is_told_as_what_it_is(cx: &mut gpui::TestAppContext) {
        const MIB: u64 = 1024 * 1024;
        let recorder = Recorder::open(cx);
        let mut answer = |id: &str, free: u64| {
            crate::recording::TEST_AVAILABLE_BYTES.set(Some(free));
            let (request, window) = recorder.walk(id);
            recorder.update(cx, |recorder, cx| {
                recorder
                    .external_walk_opened(request, Ok(window), true, cx)
                    .unwrap()
            });
            cx.run_until_parked();
            let asked = external::read(id).unwrap();
            assert!(cx.has_pending_prompt(), "{asked:?}");
            cx.simulate_prompt_answer(if free < 512 * MIB {
                crate::i18n::tr::common::ok()
            } else {
                crate::i18n::tr::common::go_back()
            });
            cx.run_until_parked();
            (asked, external::read(id).unwrap())
        };

        let (asked, ended) = answer("full", 100 * MIB);
        assert_eq!(asked.state, external::State::Failed);
        assert_eq!(
            ended.error.as_deref(),
            Some(crate::i18n::tr::main::storage::blocked("0.10").as_str())
        );

        let (asked, ended) = answer("low", 700 * MIB);
        assert_eq!(asked.state, external::State::Starting);
        assert!(
            asked.step.contains("Waiting for your answer"),
            "{}",
            asked.step
        );
        assert_eq!(ended.error.as_deref(), Some("You chose not to start it."));
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn a_recording_without_a_notes_folder_still_says_it_wants_notes(cx: &mut gpui::TestAppContext) {
        let recorder = Recorder::open(cx);
        let config = crate::ux_walk::config_path();
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(config, r#"{"outDir":"not/absolute"}"#).unwrap();
        recorder.update(cx, |recorder, cx| {
            recorder.walk.notes_choice = Some(true);
            let request = recorder
                .ux_walk_start_request(false, Some(Mode::Instant), cx)
                .unwrap()
                .expect("without a request no rule knows the recording wants notes");
            assert_eq!(request.kind, crate::ux_walk_journal::Kind::Notes);
            assert_eq!(request.directory, std::path::PathBuf::new());
            let notice = recorder.walk.notice.clone().unwrap_or_default();
            assert!(notice.starts_with("Recording without notes"), "{notice}");
        });
    }

    #[test]
    fn a_diatribe_cannot_start_without_an_input_device() {
        let missing = DiatribeMicrophone::resolve(false, &[], false);
        assert_eq!(missing, DiatribeMicrophone::Missing);
        assert!(!missing.can_start());
        assert!(!DiatribeMicrophone::resolve(true, &[], false).can_start());
        assert!(!DiatribeMicrophone::resolve(false, &[], true).can_start());

        let devices = [microphone("MacBook Pro Microphone"), microphone("USB Mic")];
        let default = DiatribeMicrophone::resolve(false, &devices, false);
        assert_eq!(
            default,
            DiatribeMicrophone::Default("MacBook Pro Microphone".into())
        );
        assert!(default.can_start());
        assert!(DiatribeMicrophone::resolve(true, &devices, false).can_start());
    }
}
