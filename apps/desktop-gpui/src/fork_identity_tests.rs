use crate::i18n::{LOCALE_ENV, init};
use crate::i18n_shipped::{Locale, tr};

const BRANDED_KEYS: &[&str] = &[
    "camera.issue.access_message",
    "capture_overlay.timer.hint_body",
    "controls.low_storage",
    "dialog.capture.approve_shortcut",
    "dialog.capture.camera_notice",
    "dialog.capture.camera_notice_instant",
    "dialog.capture.shortcut_conflict",
    "dialog.capture.shortcut_description",
    "dialog.capture.source_lost",
    "dialog.capture.tray_start_title",
    "dialog.capture.tray_stop_hint",
    "dialog.capture.tray_stop_title",
    "dialog.delete_recording.finishing_body",
    "dialog.file.unconfirmed",
    "dialog.quit.canceled",
    "dialog.quit.keep_open",
    "dialog.quit.meeting_message",
    "dialog.quit.pending",
    "dialog.quit.still_open",
    "dialog.quit.unconfirmed",
    "dialog.saving.stalled",
    "dialog.startup.failed_title",
    "dialog.startup.unresponsive",
    "dialog.startup.unresponsive_title",
    "dialog.teleprompter.hidden",
    "dialog.update.already_getting",
    "dialog.update.available",
    "dialog.update.busy",
    "dialog.update.busy_title",
    "dialog.update.no_update",
    "dialog.update.pkexec_missing",
    "dialog.update.ready",
    "dialog.update.title",
    "editor.clips.error.unreadable_audio",
    "editor.panel.style_presets.save_failed",
    "editor.panel.text_preset.sample.caption",
    "editor.tabs.captions.highlight_note",
    "editor.tabs.captions.keep_open",
    "editor.tabs.keyboard.permission_body",
    "editor.tabs.sync.auto_description",
    "editor.voiceover.permission",
    "editor.voiceover.recovery",
    "editor.voiceover.storage_failed",
    "library.field_unknown",
    "library.file_read_only",
    "local_page.calendar_denied_body",
    "local_page.calendar_title",
    "local_page.signed_in_body",
    "local_page.unknown_body",
    "login_item.failed_message",
    "login_item.failed_title",
    "login_item.offer_message",
    "login_item.offer_message_linux",
    "login_item.offer_title",
    "login_item.with_keys",
    "main.clean_capture.failed",
    "main.clean_capture.gnome",
    "main.clean_capture.kde",
    "main.clean_capture.lost",
    "main.clean_capture.setting",
    "main.clean_capture.xfce",
    "main.device.access.camera_denied",
    "main.device.access.camera_needed",
    "main.device.access.microphone_denied",
    "main.device.access.microphone_needed",
    "main.recording.paused_notice",
    "main.recovery.error.rebuild_failed",
    "main.recovery.error.still_recording",
    "main.sign_in.pending_message",
    "main.slow_upload.body",
    "main.storage.can_start",
    "menu.app.about",
    "menu.app.hide",
    "menu.app.quit",
    "message.linux.no_system_audio_source",
    "message.linux.update_appimage_only",
    "message.linux.update_arch",
    "message.linux.update_extracted_appimage",
    "message.linux.update_rpm",
    "message.linux.update_unknown_install",
    "message.permission.unavailable",
    "message.recording.crashed_before_capture",
    "message.recording.folder_unavailable",
    "message.recording.low_storage_preserved",
    "message.recording.microphone_unavailable",
    "message.recording.restart_hide_failed",
    "onboarding.customize.subtitle",
    "onboarding.customize.title",
    "onboarding.demo.editor",
    "onboarding.faq.free.answer",
    "onboarding.faq.free.question",
    "onboarding.faq.sharing.answer",
    "onboarding.faq.storage.answer",
    "onboarding.nav.continue_to_cap",
    "onboarding.nav.relaunch",
    "onboarding.nav.start",
    "onboarding.overview.subtitle",
    "onboarding.toggle.subtitle",
    "overlay.start.sign_in",
    "overlay.window.size_needs_permission_body",
    "permission.guide.input_monitoring_plus_body",
    "permission.guide.override_body",
    "permission.guide.override_title",
    "permission.guide.plus_title",
    "permission.guide.screen_plus_body",
    "permission.guide.title",
    "permission.help.done_meeting",
    "permission.help.done_window",
    "permission.help.keystrokes_body",
    "permission.help.meeting_body",
    "permission.help.relaunch_keystrokes",
    "permission.help.step_accessibility",
    "permission.help.step_choose_cap",
    "permission.help.window_body",
    "permission.help.window_step_info",
    "permission.help.window_step_override",
    "permission.help.window_title",
    "permission.onboarding.accessibility.body",
    "permission.onboarding.accessibility.title",
    "permission.onboarding.all_set.body",
    "permission.onboarding.all_set.regained",
    "permission.onboarding.camera.title",
    "permission.onboarding.checklist.regained_title",
    "permission.onboarding.checklist.title",
    "permission.onboarding.hint.add_with_plus",
    "permission.onboarding.hint.drag_into_list",
    "permission.onboarding.hint.find_in_list",
    "permission.onboarding.hint.input_monitoring_plus",
    "permission.onboarding.hint.no_prompt",
    "permission.onboarding.hint.open_settings",
    "permission.onboarding.hint.turned_off",
    "permission.onboarding.keystrokes.body",
    "permission.onboarding.microphone.title",
    "permission.onboarding.relaunch.body",
    "permission.onboarding.relaunch.hint",
    "permission.onboarding.relaunch.keystrokes_body",
    "permission.onboarding.relaunch.later",
    "permission.onboarding.screen.body",
    "permission.onboarding.screen.done_body",
    "permission.onboarding.screen.title",
    "permission.onboarding.switch_on_title",
    "pinned_screenshots.error_save",
    "pinned_screenshots.error_unreadable",
    "print_screen.failed_message",
    "print_screen.give_back_message",
    "print_screen.give_back_settings_message",
    "print_screen.in_use_message",
    "print_screen.message",
    "print_screen.title",
    "pro_link.title",
    "screenshot_canvas.redraw.failed",
    "screenshot_card.after_capture.upload_description",
    "screenshot_card.link_update_failed",
    "screenshot_card.nothing_to_restore_body",
    "screenshot_editor.project_lost",
    "settings.automations.action_unsupported",
    "settings.automations.compatibility_checked",
    "settings.automations.compatibility_unsupported",
    "settings.automations.description",
    "settings.automations.meeting.description",
    "settings.automations.template.ocr_screenshot.description",
    "settings.automations.trigger.meeting_ended.runs",
    "settings.automations.trigger.meeting_started.runs",
    "settings.automations.trigger.meeting_summary_ready.runs",
    "settings.cli.description",
    "settings.dictionary.placeholder",
    "settings.dictionary.row_description",
    "settings.feedback.agent_hint",
    "settings.feedback.cpu",
    "settings.feedback.diagnostic.confirm_body",
    "settings.feedback.diagnostic.no_cli",
    "settings.feedback.diagnostic.no_cli_sync",
    "settings.feedback.diagnostic.send",
    "settings.feedback.diagnostic.warning_body",
    "settings.feedback.email_notice",
    "settings.feedback.memory",
    "settings.feedback.unclean_exit",
    "settings.general.app.description",
    "settings.general.app.dock_icon.description",
    "settings.general.app.menu_bar_icon.description",
    "settings.general.app.menu_bar_icon.description_linux",
    "settings.general.app.menu_bar_icon.description_linux_no_tray",
    "settings.general.app.menu_bar_icon.description_windows",
    "settings.general.app.notifications.description",
    "settings.general.app.open_at_login.description",
    "settings.general.app.open_at_login.description_linux",
    "settings.general.app.open_at_login.description_linux_tray",
    "settings.general.appearance.description",
    "settings.general.excluded_windows.missing_title",
    "settings.general.language.description",
    "settings.general.privacy.streaming_mode.description",
    "settings.general.privacy.telemetry.description",
    "settings.general.recording.delete_after_upload.description",
    "settings.general.recording.hide_desktop_icons.description_windows",
    "settings.general.self_host.description",
    "settings.general.self_host.server_url",
    "settings.general.storage.description",
    "settings.general.updates.channel.description",
    "settings.general.updates.description",
    "settings.general.updates.download_policy.description",
    "settings.integrations.description",
    "settings.integrations.gdrive.connection_description",
    "settings.integrations.google_drive_description",
    "settings.integrations.s3.guide_intro",
    "settings.license.desktop_description",
    "settings.license.explore_pro",
    "settings.license.sign_in_hint",
    "settings.mcp.description",
    "settings.mcp.instructions",
    "settings.mcp.passed",
    "settings.quality.instant.auto_resolution_description",
    "settings.quality.instant.description",
    "settings.quality.instant.free_plan",
    "settings.screenshots.hdr.description",
    "settings.shortcuts.after_screenshot.hint",
    "settings.shortcuts.effect.open_picker",
    "settings.shortcuts.effect.start_selected",
    "settings.shortcuts.outcome.cancel_show_cap",
    "settings.shortcuts.outcome.cancel_stay_hidden_hint",
    "settings.shortcuts.outcome.editor_close_show_cap",
    "settings.shortcuts.outcome.editor_close_stay_hidden_hint",
    "settings.shortcuts.outcome.instant_show_cap",
    "settings.shortcuts.recording_description",
    "settings.shortcuts.sentence.open_picker",
    "settings.shortcuts.sentence.start_selected",
    "shot_entry.defaults.intro_accept",
    "shot_entry.defaults.intro_message",
    "shot_entry.defaults.intro_title",
    "shot_entry.onboarding.description",
    "shot_entry.onboarding.print_screen_description",
    "shot_entry.onboarding.print_screen_done",
    "shot_entry.onboarding.title",
    "shot_entry.shortcuts.give_back_failed_message",
    "shot_entry.shortcuts.give_back_failed_title",
    "shot_entry.shortcuts.give_back_message",
    "shot_entry.shortcuts.not_disabled",
    "shot_entry.shortcuts.restore_message",
    "text_capture.download.description",
    "text_capture.download.installed",
    "text_capture.settings.reader_description",
    "tray.quit",
    "tray.version",
    "url_api.notice.first_images",
    "url_api.notice.image",
    "url_api.notice.opening",
    "url_api.notice.screenshot",
    "url_api.prompt.message",
    "url_api.prompt.title",
    "url_api.settings.label",
    "url_api.settings.linux_stop_code_prompt",
    "url_api.settings.linux_stop_links",
    "wayland_shortcuts.declined",
    "wayland_shortcuts.hyprland",
    "wayland_shortcuts.pending",
    "wayland_shortcuts.ready",
    "wayland_shortcuts.unavailable",
];

/// Wording of upstream's Notes, which `fork_policy::NOTES` leaves out.
fn belongs_to_notes(key: &str) -> bool {
    [
        "cap_ai",
        "documents",
        "meeting",
        "meeting_setup",
        "settings.meetings",
    ]
    .iter()
    .any(|group| {
        key.strip_prefix(group)
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

fn catalog_lines(catalog: &str) -> Vec<(String, &str)> {
    let mut section = "";
    let mut lines = Vec::new();
    for line in catalog.lines() {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = name;
        } else if let Some((name, value)) = line.split_once(" = ") {
            let value = value.split(", context =").next().unwrap_or(value);
            lines.push((format!("{section}.{name}"), value));
        }
    }
    lines
}

fn catalog_keys_naming_upstream() -> Vec<String> {
    let mut keys: Vec<String> = catalog_lines(include_str!("../locales/en.toml"))
        .into_iter()
        .filter(|(key, value)| fork_brand::text(value) != *value && !belongs_to_notes(key))
        .map(|(key, _)| key)
        .collect();
    keys.sort();
    keys
}

#[test]
fn every_catalog_string_naming_cap_is_reviewed() {
    let mut reviewed: Vec<String> = BRANDED_KEYS
        .iter()
        .chain(fork_brand::KEEP_UPSTREAM_NAME)
        .map(|key| key.to_string())
        .collect();
    reviewed.sort();
    assert_eq!(
        catalog_keys_naming_upstream(),
        reviewed,
        "decide whether each new catalog string naming Cap is branded (BRANDED_KEYS) or names \
         upstream (fork_brand::KEEP_UPSTREAM_NAME)"
    );
}

#[test]
fn catalog_strings_carry_the_fork_name() {
    assert_eq!(tr::menu::app::quit(), fork_brand::text("Quit Cap"));
    assert_eq!(tr::tray::version("0.1.0"), fork_brand::text("Cap v0.1.0"));
    assert_eq!(
        tr::editor::clips::error::not_a_project(),
        "Select a Cap project folder"
    );
    assert_eq!(
        tr::onboarding::faq::free::question(),
        fork_brand::text("Is Cap free to use?")
    );
}

#[test]
fn the_dictionary_starts_empty_without_notes() {
    let words = |notes| {
        let settings = cap_meetings::settings::MeetingSettings::default();
        let settings = crate::meetings::persist::offered(settings, notes);
        settings.transcription.entries().len()
    };
    assert_eq!((words(true), words(false)), (1, 0));
}

#[test]
fn no_locale_offers_cap_pro() {
    let replaced: Vec<String> = catalog_lines(include_str!("../locales-fork/en.toml"))
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
    for entry in std::fs::read_dir(locales).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "toml") {
            continue;
        }
        let catalog = std::fs::read_to_string(&path).unwrap();
        for (key, value) in catalog_lines(&catalog) {
            assert!(
                !value.replace("\\u00A0", " ").contains("Cap Pro")
                    || belongs_to_notes(&key)
                    || replaced.contains(&key),
                "{}: {key} offers Cap Pro",
                path.display()
            );
        }
    }
}

#[test]
fn fork_wording_reads_the_same_in_every_locale() {
    const CHILD: &str = "CAP_GPUI_TEST_FORK_WORDING_LOCALES";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "fork_identity_tests::fork_wording_reads_the_same_in_every_locale",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env_remove(LOCALE_ENV)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    for locale in Locale::ALL {
        if locale == Locale::Pseudo {
            continue;
        }
        init(Some(locale.code()));
        let code = locale.code();
        assert_eq!(
            tr::settings::feedback::diagnostic::send(),
            "Send to upstream",
            "{code}"
        );
        assert_eq!(
            tr::onboarding::faq::free::question(),
            fork_brand::text("Is Cap free to use?"),
            "{code}"
        );
        assert_eq!(
            tr::main::sign_in::pending_message(),
            format!(
                "Finish signing in to {} in your browser. {} returns to the recorder when you're done.",
                fork_brand::UPSTREAM_NAME,
                fork_brand::APP_NAME
            ),
            "{code}"
        );
        assert_eq!(
            tr::settings::shortcuts::sentence::cycle_mode(),
            format!(
                "Switch between Studio, Instant, Screenshot and {}.",
                fork_brand::WALK_MODE_NAME
            ),
            "{code}"
        );
        for branded in [tr::menu::app::about(), tr::tray::quit()] {
            assert!(branded.contains(fork_brand::APP_NAME), "{code}: {branded}");
        }
    }
    init(Some(Locale::En.code()));
    assert_eq!(tr::menu::app::about(), fork_brand::text("About Cap"));
}

#[test]
fn saved_window_rules_follow_a_rename() {
    let shipped = fork_brand::text_static;
    let current = shipped("Cap Settings");
    assert!(current.contains(fork_brand::APP_NAME));
    assert_eq!(
        crate::fork_titles::current_title_among("Cap Settings", shipped),
        Some(current)
    );
    for former in fork_brand::former_names() {
        assert_eq!(
            crate::fork_titles::current_title_among(&format!("{former} Settings"), shipped),
            Some(current)
        );
    }
    assert_eq!(
        crate::fork_titles::current_title_among("Finder", shipped),
        None
    );
}

#[test]
fn fork_keeps_its_own_identity() {
    assert_eq!(crate::store::APP_IDENTIFIER, fork_brand::BUNDLE_ID);
    assert_eq!(crate::menus::APP_NAME, fork_brand::APP_NAME);
}
