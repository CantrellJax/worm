//! "Notes & action items" on an ordinary Studio or Instant recording. The recording finishes
//! exactly as it would without it; afterwards a notes journal (`Kind::Notes`) pointing at the
//! recording is processed in the background, like a diatribe, into notes, decisions and
//! action items in the walk recordings folder.

use std::path::{Path, PathBuf};

use crate::automation::NotesHold;
use crate::main_window::Mode;
use crate::mode_choice::ModeChoice;
use crate::ux_walk_journal::{Journal, Kind, Request};

pub const NAME: &str = "Notes & action items";
pub const MAKE: &str = "Make notes & action items";
const TOPIC: &str = "Notes";

/// Whether the next recording gets notes: the recorder's own toggle when it was flipped,
/// otherwise the Settings default.
pub fn wanted(default: bool, choice: Option<bool>) -> bool {
    choice.unwrap_or(default)
}

/// Notes ride on ordinary recordings only. Screenshots have nothing to transcribe, a walk or
/// diatribe always has notes, and recording into the editor adds to an existing project.
pub fn applies(choice: ModeChoice, editor_flow: bool) -> bool {
    !editor_flow && matches!(choice, ModeChoice::Capture(Mode::Studio | Mode::Instant))
}

/// The notes request for a recording that is about to start. Its topic becomes the
/// recording's name once the recording exists (`named`).
pub fn request(topic: &str) -> Result<Request, String> {
    let mut request = super::request(topic)?;
    request.kind = Kind::Notes;
    request.url.clear();
    Ok(request)
}

/// The notes request for a recording that is about to start. Without a notes folder it names
/// none and comes with the reason: the recording is made, and marked as one whose notes are
/// missing (`begin`).
pub fn start_request() -> (Request, Option<String>) {
    or_without_folder(request(TOPIC))
}

fn or_without_folder(request: Result<Request, String>) -> (Request, Option<String>) {
    match request {
        Ok(request) => (request, None),
        Err(error) => (
            Request {
                directory: PathBuf::new(),
                topic: TOPIC.into(),
                url: String::new(),
                speakers: Vec::new(),
                kind: Kind::Notes,
                project: None,
                external: None,
            },
            Some(error),
        ),
    }
}

/// The recording's own name, the topic its notes are filed under.
pub fn recording_name(project: &Path) -> String {
    cap_project::RecordingMeta::load_for_project(project)
        .ok()
        .map(|meta| meta.pretty_name.trim().to_string())
        .filter(|name| !name.is_empty())
        .or_else(|| {
            project
                .file_stem()
                .map(|stem| stem.to_string_lossy().trim().to_string())
                .filter(|name| !name.is_empty())
        })
        .unwrap_or_else(|| TOPIC.into())
}

pub fn named(mut request: Request, project: &Path) -> Request {
    request.topic = recording_name(project);
    request
}

fn probe_ms(path: &Path) -> Option<u64> {
    cap_enc_ffmpeg::remux::get_media_duration(path)
        .map(|duration| duration.as_millis() as u64)
        .filter(|ms| *ms > 0)
}

/// How long a finished recording runs, read from its media.
pub fn duration_ms(project: &Path) -> Result<u64, String> {
    let meta = cap_project::RecordingMeta::load_for_project(project)
        .map_err(|_| "Could not read this recording.".to_string())?;
    let measured = match &meta.inner {
        cap_project::RecordingMetaInner::Instant(_) => {
            probe_ms(&project.join("content/output.mp4"))
        }
        cap_project::RecordingMetaInner::Studio(studio) => {
            let segments: Option<u64> = match studio.as_ref() {
                cap_project::StudioRecordingMeta::SingleSegment { segment } => {
                    probe_ms(&meta.path(&segment.display.path))
                }
                cap_project::StudioRecordingMeta::MultipleSegments { inner } => inner
                    .segments
                    .iter()
                    .map(|segment| probe_ms(&meta.path(&segment.display.path)))
                    .sum(),
            };
            segments.or_else(|| probe_ms(&meta.output_path()))
        }
    };
    measured.ok_or_else(|| "Could not measure this recording’s length.".into())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// What a recording's mark calls these notes: the name of their folder, which ends in a UUID.
pub fn journal_id(directory: &Path) -> String {
    directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The journal of a recording that has just begun, and the hold that keeps the recording until
/// its notes are copied. The recording is marked before the journal exists, so there is no
/// journal without a mark wherever the app stops.
pub fn begin(
    request: Request,
    project: &Path,
    started_at_ms: u64,
) -> (NotesHold, Result<Journal, String>) {
    let hold = crate::automation::hold_for_notes(project, &journal_id(&request.directory));
    let journal = Journal::begin(request, project.to_path_buf(), started_at_ms);
    (hold, journal)
}

/// A completed notes journal for a recording made earlier, ready to process, with the hold that
/// keeps the recording until its copy is made. The library links the recording to these notes
/// from now on.
pub fn for_recording(project: &Path) -> Result<(PathBuf, NotesHold), String> {
    let project = project
        .canonicalize()
        .map_err(|_| "This recording could not be found.".to_string())?;
    match request(&recording_name(&project)) {
        Ok(request) => make(&project, request),
        Err(error) => {
            drop(crate::automation::hold_for_notes(
                &project,
                &crate::store::new_uuid_v4(),
            ));
            Err(error)
        }
    }
}

pub(crate) fn make(project: &Path, request: Request) -> Result<(PathBuf, NotesHold), String> {
    crate::library::ensure_not_recording_in_progress(project)?;
    let hold = crate::automation::hold_for_notes(project, &journal_id(&request.directory));
    let duration = duration_ms(project)?;
    let journal = Journal::finished(
        request,
        project.to_path_buf(),
        // The newest journal for a recording is the one its library row links to.
        now_ms(),
        duration,
    )?;
    if let Err(error) = crate::ux_walk_library::remember_journal(&journal.file()) {
        tracing::warn!(%error, "could not remember recording notes");
    }
    Ok((journal.file(), hold))
}

/// Copies the recording into the notes folder, then transcribes it and writes the brief.
/// Blocking: run it off the main thread. The recording itself is never changed. `hold` keeps a
/// rule from deleting the recording before the copy is made, and when it cannot be made, also
/// after a restart; take it before any rule can run.
pub fn process(file: &Path, hold: NotesHold) -> Result<(), String> {
    process_with(file, hold, super::run_engine)
}

pub(crate) fn process_with(
    file: &Path,
    hold: NotesHold,
    engine: impl Fn(&str, &Path) -> Result<String, String>,
) -> Result<(), String> {
    copy_then(file, "process", hold, engine)
}

/// Lets the recording go as soon as its copy is there; the notes themselves can take long.
fn copy_then(
    file: &Path,
    command: &str,
    mut hold: NotesHold,
    engine: impl Fn(&str, &Path) -> Result<String, String>,
) -> Result<(), String> {
    hold.mark();
    engine("snapshot", file)?;
    hold.copied();
    engine(command, file).map(|_| ())
}

/// Runs `command` on a finished walk again, after the copy for its notes if that is still
/// missing. Blocking.
pub fn reprocess(file: &Path, command: &str) -> Result<(), String> {
    reprocess_with(file, command, super::run_engine)
}

fn reprocess_with(
    file: &Path,
    command: &str,
    engine: impl Fn(&str, &Path) -> Result<String, String>,
) -> Result<(), String> {
    crate::ux_walk_library::reprocess_allowed(file)?;
    let (_, journal) = crate::ux_walk_library::read_walk(file)?;
    let hold = journal
        .request
        .is_notes()
        .then(|| {
            crate::automation::hold_for_missing_copy(
                &journal.source_project,
                &journal_id(&journal.request.directory),
            )
        })
        .flatten();
    match hold {
        Some(hold) => copy_then(file, command, hold, engine),
        None => engine(command, file).map(|_| ()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recorder_toggle_overrides_the_default_for_the_next_recording() {
        assert!(!wanted(false, None));
        assert!(wanted(true, None));
        assert!(wanted(false, Some(true)));
        assert!(!wanted(true, Some(false)));
    }

    #[test]
    fn notes_apply_to_ordinary_studio_and_instant_recordings_only() {
        assert!(applies(ModeChoice::Capture(Mode::Studio), false));
        assert!(applies(ModeChoice::Capture(Mode::Instant), false));
        assert!(!applies(ModeChoice::Capture(Mode::Studio), true));
        assert!(!applies(ModeChoice::Capture(Mode::Screenshot), false));
        assert!(!applies(ModeChoice::UxWalk, false));
    }

    #[test]
    fn a_notes_request_has_no_browser_and_takes_the_recording_name() {
        let project = std::env::temp_dir().join(format!(
            "notes-name-{}-{}.cap",
            std::process::id(),
            crate::store::new_uuid_v4()
        ));
        std::fs::create_dir_all(&project).unwrap();
        let request = Request {
            directory: project.with_extension("notes"),
            topic: TOPIC.into(),
            url: String::new(),
            speakers: Vec::new(),
            kind: Kind::Notes,
            project: None,
            external: None,
        };
        assert!(!request.uses_browser());
        assert!(!request.opens_walk_window());
        let stem = project.file_stem().unwrap().to_string_lossy().to_string();
        assert_eq!(named(request.clone(), &project).topic, stem);
        std::fs::write(
            project.join("recording-meta.json"),
            r#"{"pretty_name":"Standup 4 Nov","fps":30,"sample_rate":48000}"#,
        )
        .unwrap();
        assert_eq!(named(request, &project).topic, "Standup 4 Nov");
        std::fs::remove_dir_all(&project).unwrap();
    }

    #[test]
    fn a_recording_is_marked_before_its_notes_journal_exists() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("Standup.cap");
        std::fs::create_dir(&project).unwrap();
        let (mut request, _) = or_without_folder(Err("No folder".into()));
        // A journal in the mark's place can be made only while the mark is not there.
        request.directory = project.join(".notes-not-copied/notes");
        let (_hold, journal) = begin(request, &project, 1);
        assert!(journal.is_err(), "the app can crash between the two");
    }

    #[test]
    fn a_recording_that_wants_notes_without_a_notes_folder_is_marked() {
        use crate::automation::{notes_copy_missing, tests::restart_for_notes};
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("Standup.cap");
        std::fs::create_dir(&project).unwrap();
        let (request, reason) = or_without_folder(Err("No folder".into()));
        assert_eq!(reason.as_deref(), Some("No folder"));
        let (hold, journal) = begin(named(request, &project), &project, 1);
        assert_eq!(
            journal.unwrap_err(),
            "The walk recordings folder is unavailable."
        );
        drop(hold);
        restart_for_notes(&project);
        assert!(notes_copy_missing(&project));

        crate::automation::hold_for_notes(&project, "made-again").copied();
        assert!(!notes_copy_missing(&project));
    }

    /// A finished notes journal for a recording whose copy failed before.
    fn notes_without_copy(root: &Path, kind: Kind) -> (PathBuf, PathBuf) {
        let project = root.join("Standup.cap");
        std::fs::create_dir_all(&project).unwrap();
        let request = Request {
            directory: root.join("notes"),
            topic: TOPIC.into(),
            url: String::new(),
            speakers: Vec::new(),
            kind,
            project: None,
            external: None,
        };
        let journal = Journal::finished(request, project.clone(), 1, 1_000).unwrap();
        drop(crate::automation::hold_for_notes(&project, "notes"));
        (project, journal.file())
    }

    fn run_reprocess(
        file: &Path,
        command: &str,
        works: &[&str],
    ) -> (Result<(), String>, Vec<String>) {
        let ran = std::cell::RefCell::new(Vec::new());
        let result = reprocess_with(file, command, |command, _| {
            ran.borrow_mut().push(command.to_string());
            if works.contains(&command) {
                Ok(String::new())
            } else {
                Err("no space left".into())
            }
        });
        (result, ran.into_inner())
    }

    #[test]
    fn reprocessing_lets_a_recording_go_once_its_notes_copy_is_there() {
        use crate::automation::{notes_copy_missing, tests::restart_for_notes};
        for command in ["process", "process-full-transcript"] {
            let root = tempfile::tempdir().unwrap();
            let (project, file) = notes_without_copy(root.path(), Kind::Notes);
            restart_for_notes(&project);
            assert!(notes_copy_missing(&project));

            let (result, ran) = run_reprocess(&file, command, &[]);
            assert_eq!(result, Err("no space left".into()));
            assert_eq!(ran, ["snapshot"], "one try at the copy");
            assert!(notes_copy_missing(&project), "the copy failed again");

            let (result, _) = run_reprocess(&file, command, &["snapshot"]);
            assert!(result.is_err(), "the notes failed after the copy");
            assert!(!notes_copy_missing(&project));

            drop(crate::automation::hold_for_notes(&project, "notes"));
            restart_for_notes(&project);
            let (result, ran) = run_reprocess(&file, command, &["snapshot", command]);
            assert_eq!(result, Ok(()));
            assert_eq!(ran, ["snapshot", command]);
            assert!(!notes_copy_missing(&project));
            restart_for_notes(&project);
            assert!(!notes_copy_missing(&project), "also after a restart");
        }
    }

    #[test]
    fn reprocessing_lets_a_waiting_rule_go_on_right_after_the_copy() {
        use crate::automation::{notes_copy_missing, notes_copy_running};
        let root = tempfile::tempdir().unwrap();
        let (project, file) = notes_without_copy(root.path(), Kind::Notes);
        let seen = std::cell::RefCell::new(Vec::new());
        reprocess_with(&file, "process", |command, _| {
            seen.borrow_mut().push((
                command.to_string(),
                notes_copy_running(&project),
                notes_copy_missing(&project),
            ));
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(
            seen.into_inner(),
            [
                ("snapshot".to_string(), true, true),
                ("process".to_string(), false, false)
            ]
        );
    }

    #[test]
    fn reprocessing_older_notes_leaves_a_later_recording_of_the_same_name_marked() {
        use crate::automation::{hold_for_notes, notes_copy_missing, tests::restart_for_notes};
        let root = tempfile::tempdir().unwrap();
        let (project, file) = notes_without_copy(root.path(), Kind::Notes);
        std::fs::remove_dir_all(&project).unwrap();
        std::fs::create_dir(&project).unwrap();
        drop(hold_for_notes(&project, "later"));
        restart_for_notes(&project);
        let (result, ran) = run_reprocess(&file, "process", &["snapshot", "process"]);
        assert_eq!(result, Ok(()));
        assert_eq!(ran, ["process"]);
        assert!(notes_copy_missing(&project));
    }

    #[test]
    fn reprocessing_marks_nothing_when_no_copy_is_missing() {
        use crate::automation::notes_copy_missing;
        let root = tempfile::tempdir().unwrap();
        let (project, file) = notes_without_copy(root.path(), Kind::Notes);
        crate::automation::hold_for_notes(&project, "notes").copied();
        let (result, ran) = run_reprocess(&file, "process", &[]);
        assert!(result.is_err());
        assert_eq!(ran, ["process"]);
        assert!(!notes_copy_missing(&project));

        // A walk made from the same recording says nothing about its notes.
        let root = tempfile::tempdir().unwrap();
        let (project, file) = notes_without_copy(root.path(), Kind::Diatribe);
        let (result, ran) = run_reprocess(&file, "process", &["process"]);
        assert_eq!(result, Ok(()));
        assert_eq!(ran, ["process"]);
        assert!(notes_copy_missing(&project));
    }
}
