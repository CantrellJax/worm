//! `walk start|stop|status`: drive a walk or diatribe in the running desktop app for another
//! program (Z3's composer). The app records it exactly as from its own recorder and writes
//! each step to `<walk settings folder>/external-walks/<id>.json`
//! (`apps/desktop-gpui/src/ux_walk/external.rs`); this command sends the app's `start_walk`
//! / `stop_walk` deep links and reads that file back. A web page can send those links too, so
//! a start also leaves `<id>.request` with a one-time token the link repeats: the app starts
//! a walk without asking only when the two match.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::{OutputFormat, resolve_format, write_json, write_json_line};

#[derive(Args)]
pub struct WalkArgs {
    #[command(subcommand)]
    command: WalkCommands,
}

#[derive(Subcommand)]
enum WalkCommands {
    /// Start a walk (a fresh Chrome window, narrated) or a diatribe (screen and voice) in the app
    Start(WalkStart),
    /// Stop a walk started with `walk start`; it then saves and processes as usual
    Stop(WalkStop),
    /// Show where a walk stands: starting, recording, stopping, processing, ready or failed
    Status(WalkStatus),
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Mode {
    /// A walk: a fresh Chrome window, narrated. Its value is kept stable for callers.
    #[value(name = "worm")]
    Walk,
    Diatribe,
}

#[derive(Args)]
struct WalkStart {
    #[arg(long, value_enum, default_value_t = Mode::Walk)]
    mode: Mode,
    /// What the walk is about; names its folder
    #[arg(long)]
    topic: String,
    /// Start page for a walk's Chrome window (default: the start page in walk settings)
    #[arg(long)]
    url: Option<String>,
    /// Your own id for this walk (letters, digits, - and _); a new one is made if left out
    #[arg(long)]
    id: Option<String>,
    /// Seconds to wait for the recording to begin before returning its state as it stands
    #[arg(long, default_value_t = 60)]
    timeout: u64,
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

#[derive(Args)]
struct WalkStop {
    id: String,
    /// Wait until the walk is processed (ready or failed) and print its final state
    #[arg(long)]
    wait: bool,
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

#[derive(Args)]
struct WalkStatus {
    id: String,
    /// Print each change as it happens (one JSON object per line with --json) until it ends
    #[arg(long)]
    follow: bool,
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

/// How long a walk's status may be missing once the app is known to have it.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(250);

impl WalkArgs {
    pub async fn run(self, json: bool) -> Result<(), String> {
        match self.command {
            WalkCommands::Start(args) => {
                let format = resolve_format(json, args.format);
                finish(format, start(args).await)
            }
            WalkCommands::Stop(args) => {
                let format = resolve_format(json, args.format);
                finish(format, stop(args).await)
            }
            WalkCommands::Status(args) => {
                let format = resolve_format(json, args.format);
                if args.follow {
                    return finish_streamed(format, follow(&args.id, format, true).await);
                }
                finish(
                    format,
                    read(&directory(), &args.id).ok_or_else(|| unknown(&args.id)),
                )
            }
        }
    }
}

pub fn directory() -> PathBuf {
    std::env::var_os("CAP_UX_WALK_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config/ux-walk"))
        .join("external-walks")
}

pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn read(directory: &Path, id: &str) -> Option<Value> {
    if !valid_id(id) {
        return None;
    }
    let bytes = std::fs::read(directory.join(format!("{id}.json"))).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn state(status: &Value) -> &str {
    status["state"].as_str().unwrap_or_default()
}

fn is_final(status: &Value) -> bool {
    matches!(state(status), "ready" | "failed")
}

/// Not recording yet. Without a folder, "stopping" is a walk that was stopped before it began: the
/// app is still closing what it had opened.
fn is_starting(status: &Value) -> bool {
    match state(status) {
        "starting" => true,
        "stopping" => status["folder"].is_null(),
        _ => false,
    }
}

fn unknown(id: &str) -> String {
    format!("No walk with id {id}.")
}

/// How long the app honours a request (`REQUEST_LIFETIME` in the app's `external.rs`), and so the
/// longest a start waits for its first answer: the app may still be opening.
const REQUEST_LIFETIME: Duration = Duration::from_secs(90);

/// The proof left for the app that this command, not a web page, asked for the walk. The app
/// deletes it on use; what it did not use goes with this value.
struct Request {
    file: PathBuf,
    token: String,
}

impl Request {
    fn leave(directory: &Path, id: &str) -> Result<Self, String> {
        let failed = |error: std::io::Error| format!("Could not ask for the walk: {error}");
        std::fs::create_dir_all(directory).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
                .map_err(failed)?;
        }
        let file = directory.join(format!("{id}.request"));
        let abandoned = std::fs::symlink_metadata(&file)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|left| left.elapsed().is_ok_and(|age| age > REQUEST_LIFETIME));
        if abandoned {
            let _ = std::fs::remove_file(&file);
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut opened = options.open(&file).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                format!("A walk with id {id} is already being started.")
            } else {
                failed(error)
            }
        })?;
        let request = Self {
            file,
            token: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
        };
        std::io::Write::write_all(&mut opened, request.token.as_bytes()).map_err(failed)?;
        Ok(request)
    }

    /// Takes the request back. False when the app has already used it, so the walk is on its way.
    fn withdraw(&self) -> bool {
        std::fs::remove_file(&self.file).is_ok()
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.withdraw();
    }
}

/// The `start_walk` deep link, in the app's `DeepLinkAction` grammar.
fn start_link(id: &str, mode: &str, topic: &str, url: Option<&str>, token: &str) -> String {
    action_link(&json!({ "start_walk": {
        "id": id, "mode": mode, "topic": topic, "url": url, "token": token
    } }))
}

pub fn stop_link(id: &str) -> String {
    action_link(&json!({ "stop_walk": { "id": id } }))
}

fn action_link(value: &Value) -> String {
    let mut url = reqwest::Url::parse(&format!("{}://action", fork_brand::URL_SCHEME))
        .expect("the brand's URL scheme is valid");
    url.query_pairs_mut()
        .append_pair("value", &value.to_string());
    url.into()
}

/// The app bundle this CLI ships in, so a walk goes to the same build; else the installed app.
fn app_bundle() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?.canonicalize().ok()?;
    let contents = executable.parent()?.parent()?;
    let bundle = contents.parent()?;
    (bundle.extension()? == "app" && contents.join("Info.plist").exists())
        .then(|| bundle.to_path_buf())
}

fn send(link: &str) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Walks from the command line need the macOS app.".into());
    }
    let mut open = std::process::Command::new("/usr/bin/open");
    open.arg("-g");
    match app_bundle() {
        Some(bundle) => open.arg("-a").arg(bundle),
        None => open.arg("-b").arg(fork_brand::BUNDLE_ID),
    };
    let status = open
        .arg(link)
        .status()
        .map_err(|error| format!("Could not reach the app: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not open the app. Is it installed?".into())
    }
}

async fn start(args: WalkStart) -> Result<Value, String> {
    let id = args.id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    if !valid_id(&id) {
        return Err("Use only letters, digits, - and _ in a walk id (64 at most).".into());
    }
    let directory = directory();
    if read(&directory, &id).is_some() {
        return Err(format!("A walk with id {id} already exists."));
    }
    let mode = match args.mode {
        Mode::Walk => "worm",
        Mode::Diatribe => "diatribe",
    };
    let request = Request::leave(&directory, &id)?;
    send(&start_link(
        &id,
        mode,
        &args.topic,
        args.url.as_deref(),
        &request.token,
    ))?;
    first_answer(&directory, &id, &request, Duration::from_secs(args.timeout)).await
}

/// Waits for the walk to record, or for its state when `timeout` is up. Giving up on an app that
/// has not answered takes the request back first, so what this reports stays true: a walk it says
/// did not start cannot start later without the person being asked.
async fn first_answer(
    directory: &Path,
    id: &str,
    request: &Request,
    timeout: Duration,
) -> Result<Value, String> {
    let begun = Instant::now();
    let answer_by = timeout.clamp(POLL, REQUEST_LIFETIME);
    let mut taken: Option<Instant> = None;
    loop {
        match read(directory, id) {
            Some(status) if !is_starting(&status) || begun.elapsed() >= timeout => {
                return match status["error"].as_str() {
                    Some(error) if state(&status) == "failed" => Err(error.to_string()),
                    _ => Ok(status),
                };
            }
            Some(_) => {}
            None => match taken {
                Some(since) if since.elapsed() >= ANSWER_TIMEOUT => {
                    return Err(format!(
                        "The app took the request but has not said what became of it. Look at the app, or ask again with `walk status {id}`."
                    ));
                }
                None if begun.elapsed() >= answer_by => {
                    if request.withdraw() {
                        return Err(
                            "The app did not answer, so the walk was not started. Update it to a build with outside walks, and check that it can open."
                                .into(),
                        );
                    }
                    taken = Some(Instant::now());
                }
                _ => {}
            },
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn stop(args: WalkStop) -> Result<Value, String> {
    let directory = directory();
    let status = read(&directory, &args.id).ok_or_else(|| unknown(&args.id))?;
    if !is_final(&status) {
        send(&stop_link(&args.id))?;
    }
    if !args.wait {
        return Ok(read(&directory, &args.id).unwrap_or(status));
    }
    let status = follow(&args.id, OutputFormat::Text, false).await?;
    match status["error"].as_str() {
        Some(error) if state(&status) == "failed" => Err(error.to_string()),
        _ => Ok(status),
    }
}

/// Reads the status until it is final, printing each change when `print` is on, and returns
/// the final status.
async fn follow(id: &str, format: OutputFormat, print: bool) -> Result<Value, String> {
    let directory = directory();
    let mut last: Option<Value> = None;
    let mut missing = Duration::ZERO;
    loop {
        match read(&directory, id) {
            Some(status) => {
                if last.as_ref() != Some(&status) {
                    if print {
                        match format {
                            OutputFormat::Json => write_json_line(&status)?,
                            OutputFormat::Text => print_text(&status),
                        }
                    }
                    if is_final(&status) {
                        return Ok(status);
                    }
                    last = Some(status);
                }
            }
            None if missing >= ANSWER_TIMEOUT => return Err(unknown(id)),
            None => missing += POLL,
        }
        tokio::time::sleep(POLL).await;
    }
}

fn print_text(status: &Value) {
    println!(
        "{}: {}",
        state(status),
        status["step"].as_str().unwrap_or_default()
    );
    if is_final(status)
        && let Some(folder) = status["folder"].as_str()
    {
        println!("folder: {folder}");
    }
}

fn finish(format: OutputFormat, result: Result<Value, String>) -> Result<(), String> {
    match (format, result) {
        (OutputFormat::Json, Ok(status)) => write_json(&status),
        (OutputFormat::Text, Ok(status)) => {
            print_text(&status);
            if !is_final(&status) {
                println!("id: {}", status["id"].as_str().unwrap_or_default());
            }
            Ok(())
        }
        (OutputFormat::Json, Err(error)) => {
            let _ = write_json(&json!({ "error": error }));
            Err(error)
        }
        (OutputFormat::Text, Err(error)) => Err(error),
    }
}

/// `--follow` already printed each state; only a failure needs a last word.
fn finish_streamed(format: OutputFormat, result: Result<Value, String>) -> Result<(), String> {
    match result {
        Ok(status) if state(&status) == "failed" => Err(status["error"]
            .as_str()
            .unwrap_or("The walk failed.")
            .to_string()),
        Ok(_) => Ok(()),
        Err(error) => {
            if format == OutputFormat::Json {
                let _ = write_json_line(&json!({ "error": error }));
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(link: &str) -> Value {
        let url = reqwest::Url::parse(link).unwrap();
        assert_eq!(url.scheme(), fork_brand::URL_SCHEME);
        assert_eq!(url.host_str(), Some("action"));
        let (_, value) = url.query_pairs().find(|(key, _)| key == "value").unwrap();
        serde_json::from_str(&value).unwrap()
    }

    #[test]
    fn links_use_the_apps_action_grammar() {
        assert_eq!(
            decode(&start_link(
                "run-1",
                "worm",
                "Check out & pay",
                Some("https://x.test/?a=1"),
                "secret"
            )),
            json!({ "start_walk": {
                "id": "run-1", "mode": "worm", "topic": "Check out & pay", "url": "https://x.test/?a=1",
                "token": "secret"
            }})
        );
        assert_eq!(
            decode(&start_link("run-2", "diatribe", "Pricing", None, "secret")),
            json!({ "start_walk": {
                "id": "run-2", "mode": "diatribe", "topic": "Pricing", "url": null, "token": "secret"
            } })
        );
        assert_eq!(
            decode(&stop_link("run-2")),
            json!({ "stop_walk": { "id": "run-2" } })
        );
    }

    /// The app checks each of these (`requested_here` in its `external.rs`).
    #[test]
    fn a_request_is_private_random_and_gone_with_its_command() {
        let scratch = tempfile::tempdir().unwrap();
        let directory = scratch.path().join("external-walks");
        let request = Request::leave(&directory, "run-1").unwrap();
        let file = directory.join("run-1.request");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), request.token);
        assert_eq!(request.token.len(), 64);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&directory), 0o700);
            assert_eq!(mode(&file), 0o600);
        }
        assert!(
            Request::leave(&directory, "run-1").is_err(),
            "a second command cannot take over the request"
        );
        let other = Request::leave(&directory, "run-2").unwrap();
        assert_ne!(other.token, request.token);

        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - REQUEST_LIFETIME - Duration::from_secs(1))
            .unwrap();
        let again = Request::leave(&directory, "run-1").expect("an abandoned request is replaced");
        assert_ne!(again.token, request.token);
        drop((request, other, again));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    }

    fn answer(directory: &Path, state: &str) {
        std::fs::write(
            directory.join("run-1.json"),
            json!({ "id": "run-1", "state": state, "step": "", "error": null }).to_string(),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn an_app_that_never_answers_cannot_start_the_walk_later() {
        let scratch = tempfile::tempdir().unwrap();
        let request = Request::leave(scratch.path(), "run-1").unwrap();
        let error = first_answer(scratch.path(), "run-1", &request, Duration::ZERO)
            .await
            .unwrap_err();
        assert!(error.contains("did not answer"), "{error}");
        assert!(!request.file.exists());
    }

    #[tokio::test]
    async fn a_walk_the_app_took_is_not_reported_as_unanswered() {
        let scratch = tempfile::tempdir().unwrap();
        let request = Request::leave(scratch.path(), "run-1").unwrap();
        std::fs::remove_file(&request.file).unwrap();
        let waiting = first_answer(scratch.path(), "run-1", &request, Duration::ZERO);
        tokio::pin!(waiting);
        // Long past the timeout, the app has taken the request and is about to say so.
        assert!(
            tokio::time::timeout(POLL * 3, &mut waiting).await.is_err(),
            "still waiting for the app's word"
        );
        answer(scratch.path(), "recording");
        assert_eq!(waiting.await.unwrap()["state"], "recording");
    }

    #[tokio::test]
    async fn a_question_still_open_at_the_timeout_returns_the_state_as_it_stands() {
        let scratch = tempfile::tempdir().unwrap();
        let request = Request::leave(scratch.path(), "run-1").unwrap();
        answer(scratch.path(), "starting");
        let status = first_answer(scratch.path(), "run-1", &request, Duration::ZERO).await;
        assert_eq!(status.unwrap()["state"], "starting");
    }

    #[tokio::test]
    async fn a_walk_being_called_off_is_not_reported_as_started() {
        let scratch = tempfile::tempdir().unwrap();
        let request = Request::leave(scratch.path(), "run-1").unwrap();
        answer(scratch.path(), "stopping");
        let waiting = first_answer(scratch.path(), "run-1", &request, Duration::from_secs(60));
        tokio::pin!(waiting);
        assert!(
            tokio::time::timeout(POLL * 3, &mut waiting).await.is_err(),
            "the app is still putting it away"
        );
        let stopped = json!({
            "id": "run-1", "state": "failed", "error": "Stopped before it started."
        });
        std::fs::write(scratch.path().join("run-1.json"), stopped.to_string()).unwrap();
        assert_eq!(waiting.await.unwrap_err(), "Stopped before it started.");
    }

    #[test]
    fn reads_only_plain_ids_from_the_status_folder() {
        let directory =
            std::env::temp_dir().join(format!("cli-external-walks-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("run-1.json"),
            r#"{"schemaVersion":1,"id":"run-1","state":"ready","folder":"/w","error":null}"#,
        )
        .unwrap();
        let status = read(&directory, "run-1").unwrap();
        assert!(is_final(&status));
        assert_eq!(status["folder"], "/w");
        assert!(read(&directory, "../run-1").is_none());
        assert!(read(&directory, "missing").is_none());
        std::fs::remove_dir_all(directory).ok();
    }
}
