use std::path::Path;

use gpui::App;

use super::{RecordingItem, RecordingMode, open_recording_folder, open_with_system};
use crate::ux_walk_library::{WalkStatus, WalkSummary};

pub(super) fn walk_active(item: &RecordingItem) -> bool {
    item.walk.as_ref().is_some_and(WalkSummary::is_active)
}

pub(super) fn attach_walks(
    items: impl Iterator<Item = RecordingItem>,
) -> impl Iterator<Item = RecordingItem> {
    let walks = crate::ux_walk_library::index();
    items.map(move |mut item| {
        item.walk = item
            .path
            .canonicalize()
            .ok()
            .and_then(|path| walks.get(&path))
            .cloned()
            .map(|walk| notes_state(walk, &item.path));
        item
    })
}

/// What an ordinary recording's notes journal cannot say itself. A crash while recording leaves
/// it at "recording" for good, so that only counts while the recording runs.
fn notes_state(mut walk: WalkSummary, project: &Path) -> WalkSummary {
    if !walk.notes {
        return walk;
    }
    if walk.status == WalkStatus::Recording && !crate::automation::recording_with_notes(project) {
        // Stop may have completed the journal since it was read.
        walk.status = match crate::ux_walk_library::read_summary(&walk.file) {
            Ok(now) if now.status != WalkStatus::Recording => now.status,
            _ => WalkStatus::Interrupted,
        };
    }
    walk.copy_missing = crate::automation::notes_copy_failed(project);
    walk
}

/// Recorded to the end, and nothing went wrong. [`RecordingItem::opens_editor`] does not say
/// this: it is false for every Instant recording, and true for an interrupted Studio one.
pub fn finished(item: &RecordingItem) -> bool {
    !item.status.is_in_progress() && item.status.error().is_none()
}

/// A finished Instant recording or diatribe plays from its own file, shared or not.
pub fn plays(item: &RecordingItem) -> bool {
    crate::fork_policy::FORK && item.mode == RecordingMode::Instant && finished(item)
}

pub fn play_instant_recording(path: &Path, cx: &App) {
    let output = path.join("content/output.mp4");
    if output.is_file() {
        open_with_system(&output, cx);
    } else {
        open_recording_folder(path, RecordingMode::Instant, cx);
    }
}

#[cfg(all(test, target_os = "macos", feature = "ux-walk"))]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::automation::{
        hold_for_notes,
        tests::{delete_past_notes, notes_kept, notes_let_go, restart_for_notes},
    };
    use crate::settings_window::offers_notes;
    use crate::ux_walk::notes;
    use crate::ux_walk_journal::{Kind, Request};

    fn request(directory: PathBuf) -> Request {
        Request {
            directory,
            topic: "Standup".into(),
            url: String::new(),
            speakers: Vec::new(),
            kind: Kind::Notes,
            project: None,
            external: None,
        }
    }

    fn row(project: &Path, journal: &Path) -> RecordingItem {
        let mut item = super::super::recording_at(project).unwrap();
        let walk = crate::ux_walk_library::read_summary(journal).unwrap();
        item.walk = Some(notes_state(walk, project));
        item
    }

    #[tokio::test]
    async fn after_a_crash_while_recording_make_notes_lets_the_rule_delete() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().canonicalize().unwrap().join("Standup.cap");
        crate::recording::tests::save_crashed_display(&project);
        std::fs::write(
            project.join("recording-meta.json"),
            r#"{"pretty_name":"Standup","recording":true}"#,
        )
        .unwrap();
        let running = crate::library::RecordingInProgress::begin(&project);
        let (hold, journal) = notes::begin(request(root.path().join("first")), &project, 1);
        let journal = journal.unwrap().file();
        let live = row(&project, &journal);
        assert_eq!(live.walk.as_ref().unwrap().status, WalkStatus::Recording);
        assert!(!offers_notes(&live));

        std::mem::forget(hold);
        drop(running);
        restart_for_notes(&project);
        assert!(
            !offers_notes(&row(&project, &journal)),
            "there is nothing to make notes from before it is recovered"
        );
        let dirs = [project.parent().unwrap().to_path_buf()];
        super::super::recover_incomplete_recording_in(&dirs, &project).unwrap();
        assert_eq!(delete_past_notes(&project).await, notes_kept());

        let recovered = row(&project, &journal);
        assert!(offers_notes(&recovered));
        assert!(!recovered.is_active(), "the list stops waiting for it");
        let running = crate::library::RecordingInProgress::begin(&project);
        assert!(!offers_notes(&row(&project, &journal)));
        assert!(notes::make(&project, request(root.path().join("early"))).is_err());
        drop(running);

        let (journal, hold) = notes::make(&project, request(root.path().join("second"))).unwrap();
        assert!(
            !offers_notes(&row(&project, &journal)),
            "its copy is being made"
        );
        notes::process_with(&journal, hold, |_, _| Ok(String::new())).unwrap();
        assert!(!offers_notes(&row(&project, &journal)));
        assert_eq!(delete_past_notes(&project).await, notes_let_go());
        restart_for_notes(&project);
        assert_eq!(delete_past_notes(&project).await, notes_let_go());
    }

    #[test]
    fn notes_are_not_offered_between_stop_and_their_copy() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("Standup.cap");
        std::fs::create_dir(&project).unwrap();
        let (hold, journal) = notes::begin(request(root.path().join("notes")), &project, 1);
        let mut journal = journal.unwrap();
        let status = |journal: &crate::ux_walk_journal::Journal| {
            let walk = crate::ux_walk_library::read_summary(&journal.file()).unwrap();
            notes_state(walk, &project).status
        };
        assert_eq!(status(&journal), WalkStatus::Recording);
        journal.complete(1_000).unwrap();
        assert_ne!(status(&journal), WalkStatus::Recording);
        drop(hold);
    }

    #[test]
    fn notes_are_offered_again_while_only_they_can_clear_the_mark() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("Standup.cap");
        std::fs::create_dir(&project).unwrap();
        let journal = crate::ux_walk_journal::Journal::finished(
            request(root.path().join("notes")),
            project.clone(),
            1,
            1_000,
        )
        .unwrap();
        let state = || {
            let walk = crate::ux_walk_library::read_summary(&journal.file()).unwrap();
            notes_state(walk, &project).copy_missing
        };
        assert!(!state());
        let hold = hold_for_notes(&project, "notes");
        assert!(!state(), "the copy is being made");
        drop(hold);
        assert!(state());
    }
}
