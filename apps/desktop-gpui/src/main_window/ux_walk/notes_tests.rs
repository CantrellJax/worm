use gpui::App;

use super::tests::Recorder;
use crate::{
    entitlement::tests::{PAYWALL_WORDS, menu_labels},
    fork_policy::TEST_NOTES_OFF,
    hotkeys::{HotkeyAction, dispatch_without_mode},
    meetings_ui::{live, setup::OPEN_REQUESTS},
    tray::{self, Entry, TrayItem},
};

fn is_notes(item: &TrayItem) -> bool {
    matches!(
        item,
        TrayItem::MeetingToggle
            | TrayItem::MeetingOpenNotes
            | TrayItem::MeetingNewNote
            | TrayItem::MeetingEvent(_)
    )
}

fn rows(entries: Vec<Entry>, labels: &mut Vec<String>, items: &mut Vec<TrayItem>) {
    for entry in entries {
        match entry {
            Entry::Separator | Entry::ModePicker { .. } => {}
            Entry::SectionHeader { title } => labels.push(title),
            Entry::Item { title, item, .. } => {
                labels.push(title);
                items.extend(item);
            }
            Entry::Submenu {
                title,
                items: inner,
                ..
            } => {
                labels.push(title);
                rows(inner, labels, items);
            }
        }
    }
}

/// Every row of the menu bar item's menu and of the app menu.
fn menus(cx: &App) -> (Vec<String>, Vec<TrayItem>) {
    let (mut labels, mut items) = Default::default();
    let mode = crate::main_window::Mode::from_store();
    rows(
        tray::current_menu_entries(cx, mode),
        &mut labels,
        &mut items,
    );
    for menu in crate::menus::build_menus(&crate::updates::UpdateStatus::Idle, true) {
        menu_labels(&menu.items, &mut labels);
    }
    (labels, items)
}

#[gpui::test]
fn no_menu_and_no_shortcut_leads_to_notes_or_a_plan(cx: &mut gpui::TestAppContext) {
    let recorder = Recorder::open(cx);
    let calendar = recorder.settings.path().join("calendar");
    cx.update(|cx| {
        crate::meetings::Meetings::install_for_tests(Default::default(), calendar, cx);
        let (_, upstreams) = menus(cx);
        let mut notes: Vec<_> = upstreams.into_iter().filter(is_notes).collect();
        assert!(notes.len() >= 3, "upstream offers them here: {notes:?}");

        TEST_NOTES_OFF.set(true);
        let (labels, items) = menus(cx);
        assert!(items.contains(&TrayItem::OpenSettings), "{items:?}");
        assert!(!items.iter().any(is_notes), "{items:?}");
        for label in labels {
            let lower = label.to_lowercase();
            for word in PAYWALL_WORDS
                .iter()
                .chain(&["meeting", "open notes", "cloud"])
            {
                assert!(!lower.contains(word), "{label:?}");
            }
        }

        // What a row, a shortcut or anything else would call finds the door closed.
        let (windows, setups) = (cx.windows().len(), OPEN_REQUESTS.get());
        notes.push(TrayItem::MeetingEvent("standup".into()));
        for item in notes {
            tray::handle_item(item, cx);
        }
        for action in [
            HotkeyAction::ToggleMeetingNotes,
            HotkeyAction::OpenMeetingNotes,
            HotkeyAction::NewNote,
        ] {
            dispatch_without_mode(action, std::time::Instant::now(), cx);
        }
        crate::meetings_ui::documents::open_upgrade_window(cx);
        assert_eq!(cx.windows().len(), windows);
        assert_eq!(OPEN_REQUESTS.get(), setups);
        assert!(!live::recording(cx));
    });
    cx.run_until_parked();
    TEST_NOTES_OFF.set(false);
}
