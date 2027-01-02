//! Walks started by another app (Z3's composer, `cap-cli walk start`). The caller picks an id
//! and sends a `start_walk` deep link; the walk then runs exactly as one started from the
//! recorder (same recording, same `native-walk.mjs` snapshot and processing), and every step
//! is written to `<walk settings folder>/external-walks/<id>.json` for the caller to read.
//! `apps/cli/src/walk.rs` reads the same file; keep the two in step.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// A walk: a fresh Chrome window with its evidence, narrated. Its wire value is kept stable.
    #[serde(rename = "worm")]
    Walk,
    /// Talking a topic through: screen and microphone, no browser.
    Diatribe,
}

/// Where an outside walk stands. `Ready` and `Failed` are final.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Starting,
    Recording,
    Stopping,
    Processing,
    Ready,
    Failed,
}

impl State {
    pub fn is_final(self) -> bool {
        matches!(self, Self::Ready | Self::Failed)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub schema_version: u8,
    pub id: String,
    pub mode: Mode,
    pub topic: String,
    pub state: State,
    /// What is happening now, in words for the person.
    pub step: String,
    /// The walk folder, once the recording has started.
    pub folder: Option<PathBuf>,
    pub error: Option<String>,
    pub updated_at_ms: u64,
}

/// Ids name files, so only short plain ids are accepted (a UUID fits).
pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn directory() -> PathBuf {
    super::config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
        .join("external-walks")
}

fn file_in(directory: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("Invalid walk id.".into());
    }
    Ok(directory.join(format!("{id}.json")))
}

pub fn read_in(directory: &Path, id: &str) -> Option<Status> {
    let bytes = std::fs::read(file_in(directory, id).ok()?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn read(id: &str) -> Option<Status> {
    read_in(&directory(), id)
}

/// Whether this walk must not be recorded (any more). Asked by everything that prepares it and by
/// the session when it takes it over; `stop::call_off` decides it.
pub fn called_off(id: Option<&str>) -> bool {
    id.and_then(read).is_some_and(|status| status.called_off())
}

/// The folder is the person's alone: requests to start walks are left in it.
fn create_private(directory: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if std::fs::metadata(directory)?.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

pub fn write_in(directory: &Path, status: &Status) -> Result<(), String> {
    let file = file_in(directory, &status.id)?;
    create_private(directory).map_err(|e| e.to_string())?;
    let temporary = directory.join(format!(".{}.{}.tmp", status.id, std::process::id()));
    std::fs::write(
        &temporary,
        serde_json::to_vec_pretty(status).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(temporary, file).map_err(|e| e.to_string())
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Status {
    pub fn starting(id: &str, mode: Mode, topic: &str) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id: id.into(),
            mode,
            topic: topic.into(),
            state: State::Starting,
            step: match mode {
                Mode::Walk => "Opening a new Chrome window…".into(),
                Mode::Diatribe => "Starting the diatribe…".into(),
            },
            folder: None,
            error: None,
            updated_at_ms: now_millis(),
        }
    }

    /// The next step, unless the walk already ended: a final state is never overwritten.
    pub fn advance(&mut self, state: State, step: &str, folder: Option<&Path>) -> bool {
        if self.state.is_final() {
            return false;
        }
        self.state = state;
        self.step = step.into();
        if let Some(folder) = folder {
            self.folder = Some(folder.to_path_buf());
        }
        self.updated_at_ms = now_millis();
        true
    }

    /// The walk will not be recorded, or not any more: what it has open is being closed. Without
    /// a folder this is told apart from a recording that is stopping.
    pub fn call_off(&mut self) -> bool {
        if self.called_off() {
            return false;
        }
        self.folder = None;
        self.advance(State::Stopping, "Stopping before it starts…", None)
    }

    pub fn called_off(&self) -> bool {
        self.state.is_final() || self.state == State::Stopping && self.folder.is_none()
    }

    /// The recorder asks the person something before it can start; `None` once they answered.
    pub fn asks(&mut self, question: Option<&str>) -> bool {
        let step = match question {
            Some(question) => format!(
                "Waiting for your answer in {}: {question}",
                fork_brand::APP_NAME
            ),
            None => "Starting the recording…".into(),
        };
        self.state == State::Starting && self.advance(State::Starting, &step, None)
    }

    pub fn fail(&mut self, error: &str) -> bool {
        if !self.advance(State::Failed, error, None) {
            return false;
        }
        self.error = Some(error.into());
        true
    }
}

/// How long a request from `walk start` stands. It covers a cold launch of the app; the command
/// waits no longer than this for its answer.
pub const REQUEST_LIFETIME: Duration = Duration::from_secs(90);
const TOKEN_LENGTH: usize = 64;

/// The one-time secret that ties a `start_walk` link to the request `walk start` left. It has no
/// way to be written out.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token")
    }
}

/// Whether `walk start` on this Mac asked for this walk. It leaves `<id>.request`, which only a
/// program running as the person can write, and sends the same token in the link, so a web page
/// that sends a link of its own has nothing to match. Good for one use.
pub fn requested_here(directory: &Path, id: &str, token: Option<&Token>) -> bool {
    let Some(Token(token)) = token.filter(|token| token.0.len() == TOKEN_LENGTH) else {
        return false;
    };
    if !valid_id(id) {
        return false;
    }
    let file = directory.join(format!("{id}.request"));
    let Ok(metadata) = std::fs::symlink_metadata(&file) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o077 != 0 {
        return false;
    }
    let fresh = metadata
        .modified()
        .ok()
        .and_then(|written| written.elapsed().ok())
        .is_some_and(|age| age <= REQUEST_LIFETIME);
    if !fresh {
        let _ = std::fs::remove_file(&file);
        return false;
    }
    std::fs::read(&file).is_ok_and(|saved| saved == token.as_bytes())
        && std::fs::remove_file(&file).is_ok()
}

/// Holds an outside walk's id from the moment its link arrives, and answers its caller while the
/// person decides. An id already in use is refused, so a repeated link cannot restart a walk or
/// touch the one that has it. Dropped before it is settled, the question was interrupted: the
/// app was hidden, the switch changed or the window closed before anyone answered.
#[derive(Debug, PartialEq)]
pub struct Permission {
    directory: PathBuf,
    status: Status,
    settled: bool,
}

impl Permission {
    pub fn waiting(directory: PathBuf, id: &str, mode: Mode, topic: &str) -> Result<Self, String> {
        if !valid_id(id) {
            return Err("Invalid walk id.".into());
        }
        if read_in(&directory, id).is_some() {
            return Err("That walk id is already in use.".into());
        }
        let mut status = Status::starting(id, mode, topic);
        status.step = format!(
            "Waiting for you to let other apps control {}…",
            fork_brand::APP_NAME
        );
        write_in(&directory, &status)?;
        ASKED_FOR.with_borrow_mut(|walks| walks.push((directory.clone(), id.into())));
        Ok(Self {
            directory,
            status,
            settled: false,
        })
    }

    /// The same permission, unless the walk was stopped while it waited.
    pub fn unless_called_off(mut self) -> Result<Self, String> {
        match self.ended() {
            Some(stopped) => {
                self.settled = true;
                Err(stopped)
            }
            None => Ok(self),
        }
    }

    /// The person is being asked about this one walk.
    pub fn asking(&mut self) {
        self.status.step = format!("Waiting for you to confirm in {}…", fork_brand::APP_NAME);
        self.save();
    }

    /// The walk takes over its id and status, which its caller can read throughout.
    pub fn begin(self, topic: &str) -> Result<String, String> {
        self.begin_with(topic, write_in)
    }

    fn begin_with(
        self,
        topic: &str,
        write: impl FnOnce(&Path, &Status) -> Result<(), String>,
    ) -> Result<String, String> {
        let mut permission = self.unless_called_off()?;
        let id = permission.status.id.clone();
        let starting = Status::starting(&id, permission.status.mode, topic);
        if let Err(error) = write(&permission.directory, &starting) {
            let error = format!(
                "{} could not save where this stands, so it did not start: {error}",
                fork_brand::APP_NAME
            );
            permission.settle(&error);
            return Err(error);
        }
        permission.settled = true;
        Ok(id)
    }

    /// Start was pressed, but by then something else had begun, a link had stopped it or the
    /// target picker had closed.
    pub fn overtaken(self) {
        self.failed("This start was called off before you pressed Start.");
    }

    /// Links from other apps are off, or were just turned off in answer to the question.
    pub fn refused(mut self) {
        self.settle(&format!(
            "{app} is not allowed to be controlled by other apps. Turn that on in {app} Settings → General → Automation.",
            app = fork_brand::APP_NAME
        ));
    }

    pub fn failed(mut self, error: &str) {
        self.settle(error);
    }

    /// Set when the walk was stopped while it waited, which stands.
    fn ended(&self) -> Option<String> {
        read_in(&self.directory, &self.status.id)
            .filter(Status::called_off)
            .map(|status| status.step)
    }

    fn settle(&mut self, error: &str) {
        self.settled = true;
        if self.ended().is_none() && self.status.fail(error) {
            self.save();
        }
    }

    fn save(&self) {
        if let Err(error) = write_in(&self.directory, &self.status) {
            tracing::warn!(%error, "could not save outside walk status");
        }
    }
}

impl Drop for Permission {
    fn drop(&mut self) {
        if !self.settled {
            self.settle(&format!(
                "{} closed its question before you answered, so this did not start. Try again.",
                fork_brand::APP_NAME
            ));
        }
    }
}

/// Moves an outside walk on, if `id` names one. Errors are logged, never raised: the walk
/// itself must not fail because its status file could not be written.
pub fn update(id: Option<&str>, change: impl FnOnce(&mut Status) -> bool) {
    let Some(id) = id else {
        return;
    };
    let Some(mut status) = read(id) else {
        return;
    };
    if change(&mut status)
        && let Err(error) = write_in(&directory(), &status)
    {
        tracing::warn!(%error, "could not save outside walk status");
    }
}

pub fn fail(id: Option<&str>, error: &str) {
    update(id, |status| status.fail(error));
}

thread_local! {
    /// The walks this app was asked for since it opened, by their status folder and id. Links and
    /// quitting are both handled on the main thread.
    static ASKED_FOR: std::cell::RefCell<Vec<(PathBuf, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The app has just opened and runs no walk. One that was called off before the app last closed
/// unexpectedly is over, and its caller may still be waiting to hear it.
pub fn app_opened() {
    let Ok(files) = std::fs::read_dir(directory()) else {
        return;
    };
    for file in files.flatten() {
        if let Some(id) = file
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
        {
            update(Some(id), |status| {
                status.called_off() && status.fail(super::stop::STOPPED)
            });
        }
    }
}

/// The app is quitting. Nobody will record the walks that have not begun, so they say so now.
pub fn app_closing() {
    for (directory, id) in ASKED_FOR.take() {
        let Some(mut status) = read_in(&directory, &id) else {
            continue;
        };
        let begun = status.state != State::Starting && !status.called_off();
        if !begun
            && status.fail(&format!(
                "{} closed before the recording started.",
                fork_brand::APP_NAME
            ))
            && let Err(error) = write_in(&directory, &status)
        {
            tracing::warn!(%error, "could not save outside walk status");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("external-walks-{}", crate::store::new_uuid_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ids_are_plain_file_names() {
        assert!(valid_id("3f1c2b9e-0d7a-4c55-9d1e-2b8f3a6c7d10"));
        assert!(valid_id("z3_run-1"));
        for bad in ["", "../x", "a/b", "a.json", "has space", &"x".repeat(65)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_walk_waiting_for_permission_answers_its_caller() {
        let dir = scratch();
        let waiting = |id| Permission::waiting(dir.clone(), id, Mode::Walk, "Pricing");
        let mut permission = waiting("abc").unwrap();
        let status = read_in(&dir, "abc").unwrap();
        assert_eq!(status.state, State::Starting);
        assert!(status.step.contains("Waiting for you"), "{}", status.step);
        assert!(
            waiting("abc").is_err(),
            "a taken id is left to the walk that has it"
        );
        assert!(waiting("../abc").is_err());
        permission.asking();
        assert!(read_in(&dir, "abc").unwrap().step.contains("confirm"));

        assert_eq!(permission.begin("Pricing"), Ok("abc".to_string()));
        let started = read_in(&dir, "abc").expect("the caller can read it throughout");
        assert_eq!(started.step, "Opening a new Chrome window…");

        let answer = |id| {
            let status = read_in(&dir, id).unwrap();
            assert_eq!(status.state, State::Failed);
            status.error.unwrap()
        };
        waiting("refused").unwrap().refused();
        assert!(answer("refused").contains("not allowed"));
        drop(waiting("interrupted").unwrap());
        let interrupted = answer("interrupted");
        assert!(interrupted.contains("before you answered"), "{interrupted}");
        assert!(!interrupted.contains("not allowed"), "{interrupted}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn quitting_answers_every_walk_that_has_not_begun() {
        let dir = scratch();
        let waiting = |id| Permission::waiting(dir.clone(), id, Mode::Walk, "Pricing").unwrap();
        let asked = waiting("asked");
        for id in ["opening", "stopping", "recording"] {
            waiting(id).begin("Pricing").unwrap();
        }
        let change = |id, change: &dyn Fn(&mut Status) -> bool| {
            let mut status = read_in(&dir, id).unwrap();
            assert!(change(&mut status));
            write_in(&dir, &status).unwrap();
        };
        change("stopping", &|status| status.call_off());
        change("recording", &|status| {
            status.advance(State::Recording, "Recording", Some(&dir))
        });
        app_closing();
        for id in ["asked", "opening", "stopping"] {
            let status = read_in(&dir, id).unwrap();
            assert_eq!(status.state, State::Failed, "{id}");
            let error = status.error.unwrap();
            assert!(error.contains("closed before the recording"), "{error}");
        }
        assert_eq!(read_in(&dir, "recording").unwrap().state, State::Recording);
        drop(asked);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_walk_whose_start_cannot_be_saved_is_reported_as_failed() {
        let dir = scratch();
        let permission = Permission::waiting(dir.clone(), "abc", Mode::Walk, "Pricing").unwrap();
        let refused = permission.begin_with("Pricing", |_, _| Err("disk full".into()));
        let status = read_in(&dir, "abc").unwrap();
        assert_eq!(status.state, State::Failed);
        assert!(status.error.as_ref().unwrap().contains("disk full"));
        assert_eq!(refused.err(), status.error);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_walk_stopped_while_it_waits_stays_stopped() {
        let dir = scratch();
        let stop = |id: &str| {
            let permission = Permission::waiting(dir.clone(), id, Mode::Walk, "Pricing").unwrap();
            let mut status = read_in(&dir, id).unwrap();
            assert!(status.fail("Stopped before it started."));
            write_in(&dir, &status).unwrap();
            permission
        };
        assert!(stop("begun").begin("Pricing").is_err());
        stop("declined").failed("You chose not to start it.");
        drop(stop("dropped"));
        for id in ["begun", "declined", "dropped"] {
            assert_eq!(
                read_in(&dir, id).unwrap().error.as_deref(),
                Some("Stopped before it started."),
                "{id}"
            );
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn the_status_folder_is_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        write_in(&dir, &Status::starting("abc", Mode::Walk, "Pricing")).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn status_round_trips_in_the_shape_callers_read() {
        let dir = scratch();
        let mut status = Status::starting("abc", Mode::Diatribe, "Pricing");
        assert!(status.advance(
            State::Recording,
            "Recording",
            Some(Path::new("/walks/2026-11-06_10-00-Pricing-x"))
        ));
        write_in(&dir, &status).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("abc.json")).unwrap()).unwrap();
        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["mode"], "diatribe");
        assert_eq!(value["state"], "recording");
        assert_eq!(value["folder"], "/walks/2026-11-06_10-00-Pricing-x");
        assert!(value["error"].is_null());
        assert_eq!(read_in(&dir, "abc"), Some(status));
        assert!(read_in(&dir, "../abc").is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_caller_can_read_what_the_recorder_asks() {
        let mut status = Status::starting("abc", Mode::Walk, "Pricing");
        assert!(status.asks(Some("No microphone selected")));
        assert_eq!(status.state, State::Starting);
        assert_eq!(
            status.step,
            format!(
                "Waiting for your answer in {}: No microphone selected",
                fork_brand::APP_NAME
            )
        );
        assert!(status.asks(None));
        assert_eq!(status.step, "Starting the recording…");

        assert!(status.fail("Stopped before it started."));
        assert!(!status.asks(None), "a stopped walk stays stopped");
    }

    #[test]
    fn a_finished_walk_keeps_its_result() {
        let mut status = Status::starting("abc", Mode::Walk, "Checkout");
        assert!(status.advance(State::Ready, "Walk ready", Some(Path::new("/w"))));
        assert!(!status.fail("late error"));
        assert!(!status.advance(State::Processing, "again", None));
        assert_eq!(status.state, State::Ready);
        assert_eq!(status.error, None);

        let mut failed = Status::starting("abc", Mode::Walk, "Checkout");
        assert!(failed.fail("Chrome did not open"));
        assert_eq!(failed.state, State::Failed);
        assert_eq!(failed.error.as_deref(), Some("Chrome did not open"));
        assert!(!failed.advance(State::Recording, "Recording", None));
    }
}
