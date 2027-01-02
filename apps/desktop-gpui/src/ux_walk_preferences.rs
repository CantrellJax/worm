use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Map, Value};

#[derive(Clone, Copy)]
pub struct Provider {
    pub id: &'static str,
    pub label: &'static str,
    pub environment: &'static str,
    keychain_setting: &'static str,
    keychain_default: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "elevenlabs",
        label: "ElevenLabs Scribe",
        environment: "ELEVENLABS_API_KEY",
        keychain_setting: "elevenlabsKeychainItem",
        keychain_default: "ux-walk-elevenlabs",
    },
    Provider {
        id: "assemblyai",
        label: "AssemblyAI",
        environment: "ASSEMBLYAI_API_KEY",
        keychain_setting: "assemblyaiKeychainItem",
        keychain_default: "ux-walk-assemblyai",
    },
    Provider {
        id: "cloudflare",
        label: "Cloudflare Whisper",
        environment: "CLOUDFLARE_API_TOKEN",
        keychain_setting: "cloudflareKeychainItem",
        keychain_default: "ux-walk-cloudflare",
    },
    Provider {
        id: "fal",
        label: "fal.ai (ElevenLabs Scribe)",
        environment: "FAL_KEY",
        keychain_setting: "falKeychainItem",
        keychain_default: "fal-api-key",
    },
    Provider {
        id: "descript",
        label: "Descript",
        environment: "DESCRIPT_API_TOKEN",
        keychain_setting: "descriptKeychainItem",
        keychain_default: "descript-mcp-token",
    },
    Provider {
        id: "none",
        label: "None",
        environment: "",
        keychain_setting: "",
        keychain_default: "",
    },
];

/// Solo walks may use only providers that also transcribe during capture.
pub fn solo_providers() -> impl Iterator<Item = &'static Provider> {
    PROVIDERS
        .iter()
        .filter(|provider| !matches!(provider.id, "descript" | "none"))
}

pub const HANDOFFS: &[(&str, &str)] = &[
    ("copy", "Copy agent prompt"),
    ("cmux", "Open Claude in cmux"),
];

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_CONFIG_DIRECTORY: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

pub fn config_path() -> PathBuf {
    #[cfg(test)]
    if let Some(directory) = TEST_CONFIG_DIRECTORY.with_borrow(Clone::clone) {
        return directory.join("config.json");
    }
    std::env::var_os("CAP_UX_WALK_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config/ux-walk"))
        .join("config.json")
}

fn read_file(path: &Path) -> Result<Map<String, Value>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => {
            return Err(fork_brand::mode_text_static(
                "Could not read %walk% settings. Check the file permissions.",
            )
            .into());
        }
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
        fork_brand::mode_text_static(
            "%walk% settings contain invalid JSON. Repair the file before saving.",
        )
        .to_string()
    })?;
    value.as_object().cloned().ok_or_else(|| {
        fork_brand::mode_text_static(
            "%walk% settings must contain a JSON object. The file was left unchanged.",
        )
        .into()
    })
}

pub fn load() -> Result<Map<String, Value>, String> {
    read_file(&config_path())
}

pub fn text<'a>(settings: &'a Map<String, Value>, key: &str) -> &'a str {
    settings
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(match key {
            "url" => "https://onc4ll.com",
            "outDir" => "~/Movies/ux-walk",
            "transcriber" => "elevenlabs",
            "soloTranscriber" => "cloudflare",
            "language" => "en",
            "cloudflareAccountId" => "246355770c9ff4630b40496b282a7b46",
            "agent" => "copy",
            _ => "",
        })
}

/// The default for "Notes & action items" on ordinary Studio and Instant recordings.
pub const RECORDING_NOTES: &str = "recordingNotes";

/// Settings that are off until the owner turns them on.
const OFF_BY_DEFAULT: &[&str] = &["brief", RECORDING_NOTES];

pub fn enabled(settings: &Map<String, Value>, key: &str) -> bool {
    settings
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(!OFF_BY_DEFAULT.contains(&key))
}

pub fn provider(settings: &Map<String, Value>) -> Option<Provider> {
    PROVIDERS
        .iter()
        .copied()
        .find(|provider| provider.id == text(settings, "transcriber"))
}

/// The provider a walk with one speaker (`solo`) or more will use; mirrors the engine's
/// `walkTranscriber`. `cloudflare_ready` is asked only when the unset default needs it.
fn walk_provider_id<'a>(
    settings: &'a Map<String, Value>,
    solo: bool,
    cloudflare_ready: impl FnOnce() -> bool,
) -> &'a str {
    let selected = text(settings, "transcriber");
    if !solo || selected == "none" {
        return selected;
    }
    match settings.get("soloTranscriber").and_then(Value::as_str) {
        Some(chosen) if solo_providers().any(|provider| provider.id == chosen) => chosen,
        _ if cloudflare_ready() => "cloudflare",
        _ => selected,
    }
}

fn validate(key: &str, value: &Value) -> Result<(), String> {
    let valid = match key {
        "soloTranscriber" => value
            .as_str()
            .is_some_and(|id| solo_providers().any(|provider| provider.id == id)),
        "transcriber" => value
            .as_str()
            .is_some_and(|id| PROVIDERS.iter().any(|provider| provider.id == id)),
        "agent" => value
            .as_str()
            .is_some_and(|id| HANDOFFS.iter().any(|(value, _)| *value == id)),
        "askSpeakers" | "brief" | "screenNames" | "trace" | "liveTranscription"
        | RECORDING_NOTES => value.is_boolean(),
        "me"
        | "url"
        | "outDir"
        | "sourceRoot"
        | "speakers"
        | "glossary"
        | "language"
        | "cloudflareAccountId" => value.as_str().is_some_and(|text| !text.contains('\0')),
        // The default project's id, or empty for none.
        "project" => value
            .as_str()
            .is_some_and(|id| id.is_empty() || crate::ux_walk_projects::valid_id(id)),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(fork_brand::mode_text_static("That %walk% setting or value is not supported.").into())
    }
}

static NEXT_WRITE: AtomicU64 = AtomicU64::new(0);

fn update_file(path: &Path, key: &str, value: Value) -> Result<Map<String, Value>, String> {
    validate(key, &value)?;
    let mut settings = read_file(path)?;
    settings.insert(key.into(), value);
    let parent = path.parent().ok_or(fork_brand::mode_text_static(
        "%walk% settings have no parent folder.",
    ))?;
    fs::create_dir_all(parent).map_err(|_| {
        fork_brand::mode_text_static("Could not create the %walk% settings folder.")
    })?;
    let temporary = parent.join(format!(
        ".config-{}-{}.tmp",
        std::process::id(),
        NEXT_WRITE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|_| fork_brand::mode_text_static("Could not stage %walk% settings."))?;
        let mut bytes = serde_json::to_vec_pretty(&settings)
            .map_err(|_| fork_brand::mode_text_static("Could not encode %walk% settings."))?;
        bytes.push(b'\n');
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| fork_brand::mode_text_static("Could not save %walk% settings."))?;
        fs::rename(&temporary, path)
            .map_err(|_| fork_brand::mode_text_static("Could not replace %walk% settings."))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    Ok(settings)
}

pub fn save(key: &str, value: Value) -> Result<Map<String, Value>, String> {
    update_file(&config_path(), key, value)
}

fn keychain_item(settings: &Map<String, Value>, provider: Provider) -> String {
    settings
        .get(provider.keychain_setting)
        .and_then(Value::as_str)
        .unwrap_or(provider.keychain_default)
        .to_string()
}

fn account() -> String {
    std::env::var("USER").unwrap_or_default()
}

const NO_SAVED_KEY: &str = "No saved key";

/// The warning for a solo walk that also records system audio: speech on it moves the walk to the
/// selected provider.
pub fn missing_call_key_warning(settings: &Map<String, Value>) -> Option<String> {
    missing_key_warning(settings, false)
        .map(|warning| warning.replace("this walk will", "a walk with call audio will"))
}

/// Runs `key_status`, which starts a process, so call it off the main thread. `solo` is a walk
/// with one configured speaker.
pub fn missing_key_warning(settings: &Map<String, Value>, solo: bool) -> Option<String> {
    let cloudflare = PROVIDERS.iter().find(|item| item.id == "cloudflare")?;
    let ready = || key_status(settings, *cloudflare) != NO_SAVED_KEY;
    let id = walk_provider_id(settings, solo, ready);
    let provider = *PROVIDERS.iter().find(|item| item.id == id)?;
    let status = key_status(settings, provider);
    // The engine falls back to Cloudflare when ElevenLabs has no key.
    if id == "elevenlabs" && status == NO_SAVED_KEY && ready() {
        return None;
    }
    key_warning(provider, status)
}

fn key_warning(provider: Provider, status: &str) -> Option<String> {
    (provider.id != "none" && status == NO_SAVED_KEY).then(|| {
        format!(
            "No {} key is saved, so this walk will have no transcript. Add the key in Settings > {}. You can record now and run saved audio later with Resume evidence sync.",
            provider.label,
            crate::i18n::tr::settings::nav::transcription()
        )
    })
}

pub fn key_status(settings: &Map<String, Value>, provider: Provider) -> &'static str {
    if provider.id == "none" {
        return "Transcription is off";
    }
    if std::env::var(provider.environment).is_ok_and(|value| !value.is_empty()) {
        return "Using environment key";
    }
    if cfg!(target_os = "macos")
        && Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-a",
                &account(),
                "-s",
                &keychain_item(settings, provider),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    {
        "Saved in Keychain"
    } else if provider.id == "cloudflare" && wrangler_signed_in(settings) {
        "Using your Wrangler sign-in"
    } else {
        NO_SAVED_KEY
    }
}

/// Whether `wrangler whoami` lists the transcription account, which the engine uses when no
/// Cloudflare token is saved. The answer is kept for a while: asking takes a second or two.
fn wrangler_signed_in(settings: &Map<String, Value>) -> bool {
    static ANSWER: Mutex<Option<(Instant, String, bool)>> = Mutex::new(None);
    if settings
        .get("cloudflareWrangler")
        .is_some_and(|value| value == &Value::Bool(false) || value == "false")
    {
        return false;
    }
    let account = text(settings, "cloudflareAccountId");
    let Ok(mut answer) = ANSWER.lock() else {
        return false;
    };
    if let Some((asked, of, signed_in)) = answer.as_ref() {
        let keep = Duration::from_secs(if *signed_in { 600 } else { 60 });
        if of == account && asked.elapsed() < keep {
            return *signed_in;
        }
    }
    let signed_in = ask_wrangler().is_some_and(|output| whoami_lists(&output, account));
    *answer = Some((Instant::now(), account.to_string(), signed_in));
    signed_in
}

/// `wrangler whoami --json` with the PATH the walk engine is started with.
fn ask_wrangler() -> Option<Vec<u8>> {
    let path = format!(
        "/opt/homebrew/bin:/usr/local/bin:{}",
        std::env::var("PATH").unwrap_or_default()
    );
    let wrangler = std::env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join("wrangler"))
        .find(|candidate| candidate.is_file())?;
    let mut child = Command::new(wrangler)
        .args(["whoami", "--json"])
        .current_dir(std::env::temp_dir())
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let asked = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if asked.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    child.wait_with_output().ok().map(|output| output.stdout)
}

fn whoami_lists(output: &[u8], account: &str) -> bool {
    serde_json::from_slice::<Value>(output).is_ok_and(|user| {
        user["loggedIn"] == true
            && user["accounts"]
                .as_array()
                .is_some_and(|accounts| accounts.iter().any(|item| item["id"] == account))
    })
}

fn security_argument(value: &str) -> Result<String, String> {
    if value.chars().any(char::is_control) {
        return Err("Keychain names must fit on one line.".into());
    }
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('\"', "\\\"")
    ))
}

pub fn save_key(
    settings: &Map<String, Value>,
    provider: Provider,
    secret: &str,
) -> Result<(), String> {
    if provider.id == "none" {
        return Err("Enter an API key to save in the macOS Keychain.".into());
    }
    save_keychain_secret(&keychain_item(settings, provider), secret)
}

/// Saves a secret as the login Keychain item `item` for this user. The secret goes to
/// `security -i` on stdin as hex, so it never appears in any process's arguments.
pub fn save_keychain_secret(item: &str, secret: &str) -> Result<(), String> {
    if !cfg!(target_os = "macos") || item.trim().is_empty() || secret.trim().is_empty() {
        return Err("Enter an API key to save in the macOS Keychain.".into());
    }
    let account = security_argument(&account())?;
    let item = security_argument(item)?;
    let encoded = secret
        .trim()
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let mut process = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not open the macOS Keychain.")?;
    let mut input = process
        .stdin
        .take()
        .ok_or("Could not send the key to Keychain.")?;
    let write = writeln!(
        input,
        "add-generic-password -U -a {account} -s {item} -X {encoded}"
    );
    drop(input);
    let status = process
        .wait()
        .map_err(|_| "Could not confirm that Keychain saved the key.")?;
    if write.is_ok() && status.success() {
        Ok(())
    } else {
        Err("Keychain did not save the key. Unlock your login Keychain and try again.".into())
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;
    use serde_json::json;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "ux-walk-preferences-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path.join("config.json"))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn only_a_provider_without_a_key_warns() {
        let provider = |id: &str| *PROVIDERS.iter().find(|item| item.id == id).unwrap();
        let warning = key_warning(provider("assemblyai"), NO_SAVED_KEY).unwrap();
        assert!(warning.contains(provider("assemblyai").label));
        let page = crate::i18n::tr::settings::nav::transcription();
        assert!(
            warning.contains(&format!("Settings > {page}.")),
            "{warning}"
        );
        assert_eq!(
            key_warning(provider("assemblyai"), "Saved in Keychain"),
            None
        );
        assert_eq!(
            key_warning(provider("descript"), "Using environment key"),
            None
        );
        assert_eq!(key_warning(provider("none"), NO_SAVED_KEY), None);
    }

    #[test]
    fn solo_walks_default_to_cloudflare_and_keep_an_explicit_choice() {
        let settings = |json: &str| serde_json::from_str::<Map<String, Value>>(json).unwrap();
        let existing = settings(r#"{"transcriber":"elevenlabs"}"#);
        assert_eq!(walk_provider_id(&existing, true, || true), "cloudflare");
        assert_eq!(walk_provider_id(&existing, false, || true), "elevenlabs");
        assert_eq!(walk_provider_id(&existing, true, || false), "elevenlabs");
        assert_eq!(text(&existing, "soloTranscriber"), "cloudflare");
        let chosen = settings(r#"{"soloTranscriber":"assemblyai"}"#);
        assert_eq!(walk_provider_id(&chosen, true, || true), "assemblyai");
        let off = settings(r#"{"transcriber":"none"}"#);
        assert_eq!(walk_provider_id(&off, true, || true), "none");
        let fixture = Fixture::new();
        for refused in ["unknown", "descript", "none"] {
            assert!(update_file(&fixture.0, "soloTranscriber", json!(refused)).is_err());
        }
        assert!(update_file(&fixture.0, "soloTranscriber", json!("elevenlabs")).is_ok());
    }

    #[test]
    fn a_wrangler_sign_in_counts_only_for_the_transcription_account() {
        let signed_in = br#"{"loggedIn":true,"accounts":[{"id":"abc","name":"A"}]}"#;
        assert!(whoami_lists(signed_in, "abc"));
        assert!(!whoami_lists(signed_in, "other"));
        assert!(!whoami_lists(br#"{"loggedIn":false}"#, "abc"));
        assert!(!whoami_lists(b"not json", "abc"));
    }

    #[test]
    fn native_provider_choice_preserves_companion_preferences() {
        let fixture = Fixture::new();
        fs::write(&fixture.0, r##"{"transcriber":"elevenlabs","sourceRoot":"/work/app","contextSelectors":{"org":"#org"},"assemblyaiKeychainItem":"custom-item"}"##).unwrap();
        update_file(&fixture.0, "transcriber", json!("assemblyai")).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&fixture.0).unwrap()).unwrap();
        assert_eq!(saved["transcriber"], "assemblyai");
        assert_eq!(saved["sourceRoot"], "/work/app");
        assert_eq!(saved["contextSelectors"], json!({"org":"#org"}));
        assert_eq!(saved["assemblyaiKeychainItem"], "custom-item");
    }

    #[test]
    fn malformed_existing_preferences_are_never_overwritten() {
        let fixture = Fixture::new();
        for original in ["{broken", "[]", "null"] {
            fs::write(&fixture.0, original).unwrap();
            assert!(update_file(&fixture.0, "me", json!("Alex")).is_err());
            assert_eq!(fs::read_to_string(&fixture.0).unwrap(), original);
        }
    }

    #[test]
    fn credentials_and_invalid_choices_are_refused_by_json_writer() {
        let fixture = Fixture::new();
        for (key, value) in [
            ("apiKey", json!("example-secret")),
            ("transcriber", json!("unknown")),
            ("askSpeakers", json!("yes")),
            ("agent", json!("shell-command")),
        ] {
            assert!(update_file(&fixture.0, key, value).is_err());
            assert!(!fixture.0.exists());
        }
    }

    #[test]
    fn recording_notes_default_off_and_save_as_a_switch() {
        let fixture = Fixture::new();
        assert!(!enabled(&Map::new(), RECORDING_NOTES));
        assert!(enabled(&Map::new(), "askSpeakers"));
        assert!(update_file(&fixture.0, RECORDING_NOTES, json!("yes")).is_err());
        let saved = update_file(&fixture.0, RECORDING_NOTES, json!(true)).unwrap();
        assert!(enabled(&saved, RECORDING_NOTES));
        assert!(enabled(&read_file(&fixture.0).unwrap(), RECORDING_NOTES));
    }

    #[test]
    fn the_default_project_saves_as_an_id_or_none() {
        let fixture = Fixture::new();
        for refused in [json!("Acme"), json!("../x"), json!(true)] {
            assert!(update_file(&fixture.0, "project", refused).is_err());
        }
        assert_eq!(
            update_file(&fixture.0, "project", json!("acme-web")).unwrap()["project"],
            "acme-web"
        );
        assert_eq!(
            update_file(&fixture.0, "project", json!("")).unwrap()["project"],
            ""
        );
    }
}
