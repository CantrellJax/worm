use super::*;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, size};

/// Fork rows carry one more button, Share, after Open link and Edit, which
/// narrows the title and makes each row taller.
const LINK_X: f32 = if crate::fork_policy::FORK { 388. } else { 432. };
const SECOND_LINK_Y: f32 = if crate::fork_policy::FORK { 168. } else { 116. };

struct RecordingActions {
    settings: Entity<SettingsWindow>,
}

impl Render for RecordingActions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settings.update(cx, |settings, cx| {
            settings.render_recordings_list(cx).into_any_element()
        })
    }
}

pub(crate) fn settings_fixture(
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> SettingsWindow {
    let input = cx.new(|cx| ui::TextInputState::single_line(window, cx));
    let scroll = ScrollHandle::new();
    SettingsWindow {
        theme: Theme::light(),
        page: Page::Recordings,
        settings: GeneralSettings::default(),
        menu: None,
        page_scroll: scroll.clone(),
        instant_quality_anchor: ScrollAnchor::for_handle(scroll.clone()),
        studio_quality_anchor: ScrollAnchor::for_handle(scroll.clone()),
        screenshot_shortcuts_anchor: ScrollAnchor::for_handle(scroll.clone()),
        screenshot_shortcuts_scroll_request: false,
        recording_anchor: ScrollAnchor::for_handle(scroll.clone()),
        recording_scroll_request: false,
        screenshots_anchor: ScrollAnchor::for_handle(scroll),
        screenshots_scroll_request: false,
        quality_scroll_request: None,
        has_cap_pro: false,
        plan_refresh_pending: false,
        plan_refresh_failed: false,
        tool_key_listening: None,
        instant_quality_notice: None,
        studio_quality_save_failed: false,
        studio_resolution: None,
        #[cfg(target_os = "linux")]
        studio_resolution_task: None,
        pages: crate::settings_pages::PagesState::new(window, cx),
        output: super::screenshot_output_page::OutputPageState::new(window, cx),
        project_name: String::new(),
        server_url: String::new(),
        project_name_input: input.clone(),
        server_url_input: input.clone(),
        _field_events: std::array::from_fn(|_| gpui::Subscription::new(|| {})),
        recordings: Recordings::new(input.clone()),
        screenshots: Screenshots::new(input),
        capture_output: Default::default(),
        placeholders: ui::CollapsibleState::new(false),
        placeholders_task: None,
        warnings_reset: None,
        slider_track: Rc::new(Cell::new(None)),
        slider_dragging: false,
        bitrate_slider_track: Rc::new(Cell::new(None)),
        bitrate_slider_dragging: false,
        screenshot_card: Default::default(),
        windows: Vec::new(),
        focus: cx.focus_handle(),
        _sign_in_subscriptions: std::array::from_fn(|_| gpui::Subscription::new(|| {})),
        user_profile: None,
        profile_image: None,
        keyboard_nav: false,
        _keyboard_nav: gpui::Subscription::new(|| {}),
        ux_walk: crate::settings_ux_walk::UxWalkSettings::new(window, cx),
        sharing: crate::settings_sharing::SharingSettings::new(window, cx),
    }
}

fn row(root: &str) -> RecordingRow {
    RecordingRow {
        item: RecordingItem {
            path: PathBuf::from(root).join("same-name.cap"),
            pretty_name: "Same name".into(),
            mode: RecordingMode::Studio,
            status: library::RecordingStatus::Complete,
            upload: None,
            clip_count: 1,
            walk: None,
            sharing: Some(format!("https://cap.test/{root}")),
            sort_time_millis: 0.,
            thumbnail: None,
            thumbnail_version: None,
            audio_only: false,
        },
        thumbnail: None,
        thumbnail_stale: false,
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear();
    });
}

fn open_two_recordings(cx: &mut TestAppContext) -> (Entity<SettingsWindow>, VisualTestContext) {
    let window = cx.open_window(size(px(600.), px(300.)), |window, cx| RecordingActions {
        settings: cx.new(|cx| {
            let mut settings = settings_fixture(window, cx);
            settings.recordings.items = Some(vec![row("first"), row("second")]);
            settings
        }),
    });
    let settings = window
        .read_with(cx, |view, _| view.settings.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    (settings, visual)
}

#[gpui::test]
fn held_recording_action_does_not_move_to_a_different_recording(cx: &mut TestAppContext) {
    let (settings, mut visual) = open_two_recordings(cx);
    let link = point(px(LINK_X), px(40.));
    visual.simulate_mouse_move(link, None, Modifiers::none());
    visual.simulate_mouse_down(link, MouseButton::Left, Modifiers::none());
    settings.update(&mut visual, |settings, _| {
        settings.recordings.items.as_mut().unwrap().remove(0);
    });
    draw(&mut visual);
    visual.simulate_mouse_up(link, MouseButton::Left, Modifiers::none());
    assert_eq!(visual.opened_url(), None);
    visual.simulate_click(link, Modifiers::none());
    assert_eq!(
        visual.opened_url().as_deref(),
        Some("https://cap.test/second")
    );
}

#[gpui::test]
fn held_recording_action_survives_an_unchanged_refresh(cx: &mut TestAppContext) {
    let (settings, mut visual) = open_two_recordings(cx);
    let link = point(px(LINK_X), px(40.));
    visual.simulate_mouse_move(link, None, Modifiers::none());
    visual.simulate_mouse_down(link, MouseButton::Left, Modifiers::none());
    settings.update(&mut visual, |settings, _| {
        settings.recordings.items = Some(vec![row("first"), row("second")]);
    });
    draw(&mut visual);
    visual.simulate_mouse_up(link, MouseButton::Left, Modifiers::none());
    assert_eq!(
        visual.opened_url().as_deref(),
        Some("https://cap.test/first")
    );
}

#[gpui::test]
fn held_recording_action_follows_the_same_recording_after_reordering(cx: &mut TestAppContext) {
    let (settings, mut visual) = open_two_recordings(cx);
    let old_link = point(px(LINK_X), px(SECOND_LINK_Y));
    let new_link = point(px(LINK_X), px(40.));
    visual.simulate_mouse_move(old_link, None, Modifiers::none());
    visual.simulate_mouse_down(old_link, MouseButton::Left, Modifiers::none());
    settings.update(&mut visual, |settings, _| {
        settings.recordings.items.as_mut().unwrap().remove(0);
    });
    draw(&mut visual);
    visual.simulate_mouse_move(new_link, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_up(new_link, MouseButton::Left, Modifiers::none());
    assert_eq!(
        visual.opened_url().as_deref(),
        Some("https://cap.test/second")
    );
}

/// Play, Share, Open recording bundle and Delete, with Share second.
#[cfg(feature = "ux-walk")]
#[gpui::test]
fn only_a_finished_instant_recording_can_be_shared(cx: &mut TestAppContext) {
    use library::RecordingStatus;
    for (status, shares) in [
        (RecordingStatus::Complete, true),
        (RecordingStatus::InProgress, false),
        (
            RecordingStatus::Failed {
                error: "No picture".into(),
            },
            false,
        ),
    ] {
        let (settings, mut visual) = open_two_recordings(cx);
        settings.update(&mut visual, |settings, _| {
            let mut row = row("instant");
            row.item.mode = RecordingMode::Instant;
            row.item.sharing = None;
            row.item.status = status;
            settings.recordings.items = Some(vec![row]);
        });
        draw(&mut visual);
        visual.simulate_click(point(px(482.), px(40.)), Modifiers::none());
        settings.read_with(&visual, |settings, _| {
            // Without a sharing server, Share leads to its settings.
            assert_eq!(settings.page == Page::Sharing, shares);
        });
    }
}

/// Somebody who has just hidden something would otherwise send the video that still shows it.
#[cfg(feature = "ux-walk")]
#[gpui::test]
fn a_recording_edited_since_its_export_goes_to_the_editor_instead_of_out(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("same-name.cap");
    std::fs::create_dir_all(project.join("output")).unwrap();
    std::fs::write(
        project.join("recording-meta.json"),
        r#"{"pretty_name":"Same name","display":{"path":"display.mp4","fps":30}}"#,
    )
    .unwrap();
    let meta = cap_project::RecordingMeta::load_for_project(&project).unwrap();
    let mut edit = cap_project::ProjectConfiguration::default();
    edit.write(&project).unwrap();
    std::fs::write(meta.output_path(), b"video").unwrap();
    cap_export::shown_edit::ShownEdit::new(&meta, &edit).note(&meta.output_path());

    // Nothing drives this runtime, so the share below starts and never sends anything.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    cx.update(|cx| {
        gpui_tokio::init_from_handle(cx, runtime.handle().clone());
        crate::session::RecordingSession::init(cx);
        crate::app_windows::register_windows(gpui::WindowHandle::new(u64::MAX.into()), cx);
    });
    crate::fork_sharing::TEST_ENABLED.set(true);
    let (settings, mut visual) = open_two_recordings(cx);
    let mut share = || {
        settings.update(&mut visual, |settings, _| {
            let mut row = row("studio");
            row.item.path = project.clone();
            row.item.sharing = None;
            settings.recordings = Recordings::new(settings.project_name_input.clone());
            settings.recordings.items = Some(vec![row]);
        });
        draw(&mut visual);
        visual.simulate_click(point(px(482.), px(40.)), Modifiers::none());
        settings.read_with(&visual, |settings, _| {
            (
                settings.recordings.fork.busy(&project),
                settings.recordings.fork.notice_text(),
            )
        })
    };
    let (sharing, notice) = share();
    assert!(sharing, "its export shows the latest edit: {notice}");

    // Keeps the editor that Share asks for from opening here.
    let _held = library::ProjectOpenInEditor::begin(&project).unwrap();
    edit.camera.hide = true;
    edit.write(&project).unwrap();
    let (sharing, notice) = share();
    crate::fork_sharing::TEST_ENABLED.set(false);
    assert!(!sharing, "{notice}");
    assert!(
        notice.starts_with("Export this recording in the editor"),
        "{notice}"
    );
}

#[gpui::test]
fn recording_settings_link_opens_general_at_recording_section(cx: &mut TestAppContext) {
    cx.update(SignIn::init);
    let window = cx.open_window(
        size(px(SETTINGS_WIDTH), px(SETTINGS_HEIGHT)),
        |window, cx| SettingsWindow::new_with_theme(Page::Recordings, Theme::light(), window, cx),
    );
    let settings = window.entity(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    settings.update_in(&mut visual, |settings, window, cx| {
        settings.show_recording_settings(window, cx);
    });
    draw(&mut visual);
    let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert!(ran > 0);
    draw(&mut visual);
    settings.read_with(&visual, |settings, _| {
        assert_eq!(settings.page, Page::General);
        assert!(!settings.recording_scroll_request);
        let viewport = settings.page_scroll.bounds();
        let offset = settings.page_scroll.offset();
        assert!(offset.y < px(0.));
        let recording = settings
            .page_scroll
            .bounds_for_item(3 + usize::from(crate::fork_policy::FORK))
            .expect("recording section bounds");
        let top_in_view = recording.top() + offset.y;
        assert!(top_in_view >= viewport.top() - px(1.) && top_in_view < viewport.bottom());
    });
}
