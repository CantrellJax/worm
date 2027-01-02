//! Which edit an exported video or a sharing link shows. Whoever shares a recording asks here
//! before handing out a video made earlier.
//!
//! The age of a file does not tell. An edit saved while an export runs is older than the video
//! without being in it, and opening or copying a project makes its files newer without an edit. So
//! an export into the project leaves a note beside its video: a fingerprint of the edit it shows,
//! and the size of the video the note is about.

use std::path::{Path, PathBuf};

use cap_project::{ProjectConfiguration, RecordingMeta};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

const NOTE: &str = "shown-edit.json";

#[derive(Serialize, Deserialize)]
struct Note {
    edit: String,
    bytes: u64,
}

fn fingerprint(config: &ProjectConfiguration) -> Option<String> {
    let mut edit = config.clone();
    // Not edits: enhancing is a choice of each export, and everything that reads a project fills in
    // the same automatic offsets.
    edit.screen_enhancement = Default::default();
    edit.clips.retain(|clip| !clip.offsets_auto_calculated);
    let digest = Sha256::digest(edit.to_file_json().ok()?);
    Some(format!("sha256:{digest:x}"))
}

/// Whether `edit` is the one saved in the project now. Old projects keep their captions in a file
/// of their own, which the editor reads and the other exports do not.
fn is_saved(meta: &RecordingMeta, edit: &str) -> bool {
    [
        ProjectConfiguration::load_read_only(&meta.project_path),
        meta.try_project_config_read_only(),
    ]
    .iter()
    .flatten()
    .any(|saved| fingerprint(saved).as_deref() == Some(edit))
}

/// The edit an export shows, to be noted once its video is in place.
pub struct ShownEdit {
    video: PathBuf,
    edit: Option<String>,
}

impl ShownEdit {
    pub fn new(meta: &RecordingMeta, config: &ProjectConfiguration) -> Self {
        Self {
            video: meta.output_path(),
            edit: fingerprint(config),
        }
    }

    /// Does nothing for a video outside the project: nobody shares that one on their own.
    pub fn note(&self, video: &Path) {
        let same = |path: &Path| path.canonicalize().ok();
        if same(video).is_none() || same(video) != same(&self.video) {
            return;
        }
        let noted = video.metadata().and_then(|video| {
            let edit = self.edit.clone().unwrap_or_default();
            let bytes = video.len();
            std::fs::write(
                self.video.with_file_name(NOTE),
                serde_json::to_vec(&Note { edit, bytes })?,
            )
        });
        if let Err(error) = noted {
            tracing::warn!(%error, "This export counts as older than the edit");
        }
    }
}

/// The edit the exported video of this recording shows, when that is known.
pub fn exported(meta: &RecordingMeta) -> Option<String> {
    let video = meta.output_path();
    let note = std::fs::read(video.with_file_name(NOTE)).ok()?;
    let note: Note = serde_json::from_slice(&note).ok()?;
    (video.metadata().ok()?.len() == note.bytes).then_some(note.edit)
}

/// The video to share as it is. `None` for a Studio recording that was never exported, was edited
/// since, or was exported before exports were noted. An Instant recording has no edits.
pub fn current_video(meta: &RecordingMeta) -> Option<PathBuf> {
    let current =
        meta.studio_meta().is_none() || exported(meta).is_some_and(|edit| is_saved(meta, &edit));
    Some(meta.output_path()).filter(|video| current && video.is_file())
}

/// Whether the saved sharing link shows the recording as it is edited now.
pub fn link_is_current(meta: &RecordingMeta) -> bool {
    let Some(link) = &meta.sharing else {
        return false;
    };
    meta.studio_meta().is_none()
        || link
            .content_hash
            .as_ref()
            .is_some_and(|edit| is_saved(meta, edit))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STUDIO: &str = r#"{"pretty_name":"rec","display":{"path":"display.mp4","fps":30}}"#;
    const INSTANT: &str = r#"{"pretty_name":"rec","fps":30,"sample_rate":48000}"#;

    fn recording(meta: &str) -> (tempfile::TempDir, RecordingMeta) {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("recording-meta.json"), meta).unwrap();
        ProjectConfiguration::default()
            .write(project.path())
            .unwrap();
        let meta = RecordingMeta::load_for_project(project.path()).unwrap();
        (project, meta)
    }

    fn export(meta: &RecordingMeta, config: &ProjectConfiguration) {
        let video = meta.output_path();
        std::fs::create_dir_all(video.parent().unwrap()).unwrap();
        std::fs::write(&video, b"video").unwrap();
        ShownEdit::new(meta, config).note(&video);
    }

    fn edit(meta: &RecordingMeta, change: impl FnOnce(&mut ProjectConfiguration)) {
        let mut config = ProjectConfiguration::load(&meta.project_path).unwrap();
        change(&mut config);
        config.write(&meta.project_path).unwrap();
    }

    fn exported_now(meta: &RecordingMeta) {
        export(
            meta,
            &ProjectConfiguration::load(&meta.project_path).unwrap(),
        );
    }

    #[test]
    fn an_edit_makes_the_exported_video_old_until_it_is_undone_or_exported() {
        let (_project, meta) = recording(STUDIO);
        assert_eq!(current_video(&meta), None, "never exported");
        exported_now(&meta);
        assert_eq!(current_video(&meta), Some(meta.output_path()));
        edit(&meta, |config| config.camera.hide = true);
        assert_eq!(current_video(&meta), None, "the camera is still in it");
        edit(&meta, |config| config.camera.hide = false);
        assert!(current_video(&meta).is_some());
        edit(&meta, |config| config.background.padding += 0.1);
        exported_now(&meta);
        assert!(current_video(&meta).is_some());
    }

    #[test]
    fn a_newer_project_file_without_an_edit_leaves_the_video_current() {
        let (_project, meta) = recording(STUDIO);
        edit(&meta, |config| config.background.padding = 0.1 + 0.2);
        exported_now(&meta);
        // Opening the editor fills in the offsets of each clip and saves them.
        edit(&meta, |config| {
            config.clips.push(cap_project::ClipConfiguration {
                offsets_auto_calculated: true,
                ..Default::default()
            });
        });
        assert!(current_video(&meta).is_some(), "opened");
        edit(&meta, |config| {
            config.screen_enhancement = cap_project::ScreenEnhancement::on();
        });
        assert!(current_video(&meta).is_some(), "enhanced");

        let copy = tempfile::tempdir().unwrap();
        std::fs::create_dir(copy.path().join("output")).unwrap();
        for file in [
            "project-config.json",
            "output/shown-edit.json",
            "output/result.mp4",
            "recording-meta.json",
        ] {
            std::fs::copy(meta.project_path.join(file), copy.path().join(file)).unwrap();
        }
        let copied = RecordingMeta::load_for_project(copy.path()).unwrap();
        assert!(current_video(&copied).is_some(), "copied");
        edit(&copied, |config| {
            config.clips[0].offsets_auto_calculated = false
        });
        assert_eq!(current_video(&copied), None, "offsets set by hand");
    }

    #[test]
    fn an_edit_saved_while_the_export_runs_is_not_in_it() {
        let (_project, meta) = recording(STUDIO);
        let rendered = ProjectConfiguration::load(&meta.project_path).unwrap();
        edit(&meta, |config| config.camera.hide = true);
        export(&meta, &rendered);
        assert_eq!(current_video(&meta), None);
    }

    #[test]
    fn a_video_nobody_noted_is_old() {
        let (_project, meta) = recording(STUDIO);
        exported_now(&meta);
        std::fs::write(meta.output_path(), b"from an older version").unwrap();
        assert_eq!(current_video(&meta), None, "another video");
        exported_now(&meta);
        std::fs::remove_file(meta.output_path().with_file_name(NOTE)).unwrap();
        assert_eq!(current_video(&meta), None, "no note");
    }

    #[test]
    fn captions_kept_in_a_file_of_their_own_are_no_edit() {
        let (project, meta) = recording(STUDIO);
        let captions = cap_project::CaptionsData::default();
        std::fs::write(
            project.path().join("captions.json"),
            serde_json::to_vec(&captions).unwrap(),
        )
        .unwrap();
        assert!(meta.project_config().captions.is_some());
        export(&meta, &meta.project_config());
        assert!(current_video(&meta).is_some(), "by the editor");
        exported_now(&meta);
        assert!(current_video(&meta).is_some(), "by everything else");
    }

    #[test]
    fn a_link_is_current_while_it_shows_the_current_edit() {
        let (_project, mut meta) = recording(STUDIO);
        assert!(!link_is_current(&meta));
        exported_now(&meta);
        let mut link = cap_project::SharingMeta {
            id: "id".into(),
            link: "https://example.invalid/s/id".into(),
            content_hash: None,
        };
        meta.sharing = Some(link.clone());
        assert!(!link_is_current(&meta), "made by an older version");
        link.content_hash = exported(&meta);
        meta.sharing = Some(link);
        assert!(link_is_current(&meta));
        edit(&meta, |config| config.camera.hide = true);
        assert!(!link_is_current(&meta));
        exported_now(&meta);
        assert!(
            !link_is_current(&meta),
            "a new export is not in the old link"
        );
    }

    #[test]
    fn an_instant_recording_has_no_edits() {
        let (project, mut meta) = recording(INSTANT);
        std::fs::create_dir(project.path().join("content")).unwrap();
        std::fs::write(meta.output_path(), b"video").unwrap();
        assert_eq!(current_video(&meta), Some(meta.output_path()));
        meta.sharing = Some(cap_project::SharingMeta {
            id: "id".into(),
            link: "https://example.invalid/s/id".into(),
            content_hash: None,
        });
        assert!(link_is_current(&meta));
    }
}
