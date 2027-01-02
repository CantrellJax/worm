//! Fork-only: a walk started by a link. `walk start` on this Mac proves itself with the one-time
//! token it left for the app (`ux_walk::external::requested_here`) and starts at once. Any other
//! link, which a web page can send too, asks the person every time and names the page it opens.

use gpui::App;
use reqwest::Url;

use crate::{
    app_windows,
    i18n::tr,
    ux_walk::external::{self, Mode, Permission, Token},
};

const SHOWN_TOPIC_CHARS: usize = 80;
const SHOWN_PAGE_CHARS: usize = 200;

/// A walk link as it arrived. The token is spent on arrival, so time passed in the queue or at
/// the first-use question never makes a fresh request an old one.
#[derive(Debug, PartialEq)]
pub(super) struct Request {
    id: String,
    mode: Mode,
    topic: String,
    url: Option<String>,
    requested_here: bool,
    /// The hold on the walk's id, or why it cannot have it.
    permission: Result<Permission, String>,
}

impl Request {
    pub(super) fn new(
        id: String,
        mode: Mode,
        topic: String,
        url: Option<String>,
        token: Option<Token>,
    ) -> Self {
        Self::new_in(external::directory(), id, mode, topic, url, token)
    }

    fn new_in(
        directory: std::path::PathBuf,
        id: String,
        mode: Mode,
        topic: String,
        url: Option<String>,
        token: Option<Token>,
    ) -> Self {
        Self {
            requested_here: external::requested_here(&directory, &id, token.as_ref()),
            permission: Permission::waiting(directory, &id, mode, &topic),
            id,
            mode,
            topic,
            url,
        }
    }

    /// The link without its token, as the first-use question shows it.
    pub(super) fn link(&self) -> super::DeepLinkAction {
        super::DeepLinkAction::StartWalk {
            id: self.id.clone(),
            mode: self.mode,
            topic: self.topic.clone(),
            url: self.url.clone(),
            token: None,
        }
    }

    pub(super) fn refused(self) {
        if let Ok(permission) = self.permission {
            permission.refused();
        }
    }

    pub(super) fn start(self, cx: &mut App) -> Result<(), String> {
        let Self {
            id,
            mode,
            topic,
            url,
            requested_here,
            permission,
        } = self;
        let mut permission = permission?.unless_called_off()?;
        if requested_here {
            return begin(permission, mode, topic, url, cx);
        }

        let main = cx.global::<app_windows::AppWindows>().main;
        let prepared = main
            .update(cx, |view, _, cx| {
                let page = view.external_walk_page(mode, url.as_deref(), cx)?;
                let permit = view.prepare_deep_link_start(cx)?;
                let (microphone, camera) = view.external_walk_inputs(mode);
                let detail = confirmation_detail(
                    &topic,
                    page.as_ref(),
                    microphone.as_deref(),
                    camera.as_deref(),
                );
                Ok((permit, detail))
            })
            .map_err(|_| "The recording window is unavailable".to_string())
            .and_then(|prepared| prepared);
        let (permit, detail) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                permission.failed(&error);
                return Err(error);
            }
        };
        permission.asking();
        permit.ask();
        permit.for_outside(&id);
        app_windows::show_main_window(cx);
        cx.activate(true);
        let answer = main.update(cx, |_, window, cx| {
            window.prompt(
                gpui::PromptLevel::Info,
                tr::main::link_start::title(),
                Some(&detail),
                &[
                    gpui::PromptButton::ok(tr::main::link_start::start()),
                    gpui::PromptButton::cancel(tr::common::cancel()),
                ],
                cx,
            )
        });
        let Ok(answer) = answer else {
            let _ = main.update(cx, |view, _, _| view.finish_deep_link_start(&permit));
            let error = "The recording window is unavailable";
            permission.failed(error);
            return Err(error.into());
        };
        cx.spawn(async move |cx| {
            let answer = answer.await;
            cx.update(|cx| {
                let current = permit.is_current(cx);
                let _ = main.update(cx, |view, _, cx| {
                    view.finish_deep_link_start(&permit);
                    cx.notify();
                });
                if let Some(permission) = confirmed(permission, answer.ok(), current)
                    && let Err(error) = begin(permission, mode, topic, url, cx)
                {
                    tracing::error!(%error, "could not start a walk from a link");
                }
            });
        })
        .detach();
        Ok(())
    }
}

/// The permission to go on with, or none once the caller has been told why not. `pressed` is the
/// button, none when the question closed without one.
fn confirmed(permission: Permission, pressed: Option<usize>, current: bool) -> Option<Permission> {
    match pressed {
        Some(0) if current => return Some(permission),
        Some(0) => permission.overtaken(),
        Some(_) => permission.failed("You chose not to start it."),
        None => drop(permission),
    }
    None
}

fn begin(
    permission: Permission,
    mode: Mode,
    topic: String,
    url: Option<String>,
    cx: &mut App,
) -> Result<(), String> {
    let main = cx.global::<app_windows::AppWindows>().main;
    main.update(cx, |view, _, cx| {
        view.start_external_walk(permission, mode, topic, url, cx)
    })
    .map_err(|_| "The recording window is unavailable".to_string())
    .and_then(|started| started)
}

/// The sender writes the topic and the address, so neither can add lines of its own or push the
/// site's name out of sight.
fn confirmation_detail(
    topic: &str,
    page: Option<&Url>,
    microphone: Option<&str>,
    camera: Option<&str>,
) -> String {
    let none = tr::main::link_start::none();
    let mut lines = vec![tr::main::link_start::requested().to_string(), String::new()];
    lines.push(match page {
        Some(page) => format!(
            "Opens {} in a new Chrome window and records it",
            page.host_str().unwrap_or_default()
        ),
        None => "Records your screen".to_string(),
    });
    if let Some(page) = page {
        lines.push(format!("Page: {}", shown(page.as_str(), SHOWN_PAGE_CHARS)));
    }
    let topic = shown(topic, SHOWN_TOPIC_CHARS);
    if !topic.is_empty() {
        lines.push(format!("Topic: {topic}"));
    }
    lines.push(tr::main::link_start::microphone(microphone.unwrap_or(none)));
    lines.push(tr::main::link_start::camera(camera.unwrap_or(none)));
    lines.join("\n")
}

fn shown(text: &str, limit: usize) -> String {
    let steers_layout = |c: &char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let mut text: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control() && !steers_layout(c))
        .collect();
    if let Some((cut, _)) = text.char_indices().nth(limit) {
        text.truncate(cut);
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ux_walk::external::{REQUEST_LIFETIME, State, read_in};

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// A link with `token` for the walk `id`, through the same parsing as one from the system.
    fn link(id: &str, token: Option<&str>) -> super::super::DeepLinkAction {
        let value = serde_json::json!({ "start_walk": {
            "id": id, "mode": "worm", "topic": "Checkout", "url": "https://example.com/pay",
            "token": token,
        }});
        let url = Url::parse_with_params(
            &format!("{}://action", fork_brand::URL_SCHEME),
            &[("value", value.to_string())],
        )
        .unwrap();
        super::super::DeepLinkAction::try_from(&url).unwrap()
    }

    fn arrive(directory: &std::path::Path, id: &str, token: Option<&str>) -> Request {
        let super::super::DeepLinkAction::StartWalk {
            id,
            mode,
            topic,
            url,
            token,
        } = link(id, token)
        else {
            panic!("a walk link")
        };
        Request::new_in(directory.to_path_buf(), id, mode, topic, url, token)
    }

    /// What `walk start` leaves for the app (`apps/cli/src/walk.rs`).
    fn leave_request(directory: &std::path::Path, id: &str) -> std::path::PathBuf {
        use std::io::Write as _;
        let path = directory.join(format!("{id}.request"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&path)
            .unwrap()
            .write_all(TOKEN.as_bytes())
            .unwrap();
        path
    }

    #[test]
    fn a_walk_asked_for_on_this_mac_starts_once_without_a_question() {
        let dir = tempfile::tempdir().unwrap();
        let file = leave_request(dir.path(), "run-1");
        let first = arrive(dir.path(), "run-1", Some(TOKEN));
        assert!(first.requested_here);
        assert!(first.permission.is_ok());
        assert!(!file.exists(), "the request is spent");

        let replay = arrive(dir.path(), "run-1", Some(TOKEN));
        assert!(!replay.requested_here);
        assert_eq!(
            replay.permission,
            Err("That walk id is already in use.".to_string())
        );
        assert_eq!(
            read_in(dir.path(), "run-1").unwrap().state,
            State::Starting,
            "a repeat leaves the first walk alone"
        );

        drop(first);
        std::fs::remove_file(dir.path().join("run-1.json")).unwrap();
        let later = arrive(dir.path(), "run-1", Some(TOKEN));
        assert!(!later.requested_here && later.permission.is_ok(), "asks");
    }

    #[test]
    fn a_link_without_the_right_token_asks() {
        let dir = tempfile::tempdir().unwrap();
        let file = leave_request(dir.path(), "run-1");
        let wrong = TOKEN.replace('0', "1");
        for (id, token) in [
            ("run-1", None),
            ("run-1", Some("")),
            ("run-1", Some(wrong.as_str())),
            ("run-2", Some(TOKEN)),
            ("../run-1", Some(TOKEN)),
        ] {
            let request = arrive(dir.path(), id, token);
            assert!(!request.requested_here, "{id} {token:?}");
            drop(request);
            let _ = std::fs::remove_file(dir.path().join(format!("{id}.json")));
        }
        assert!(file.exists(), "a guess does not spend the real request");
        assert!(arrive(dir.path(), "run-1", Some(TOKEN)).requested_here);
    }

    #[test]
    fn an_old_unfinished_or_shared_request_asks() {
        let dir = tempfile::tempdir().unwrap();
        let file = leave_request(dir.path(), "old");
        let written =
            std::time::SystemTime::now() - REQUEST_LIFETIME - std::time::Duration::from_secs(1);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(written)
            .unwrap();
        assert!(!arrive(dir.path(), "old", Some(TOKEN)).requested_here);
        assert!(!file.exists());

        std::fs::write(leave_request(dir.path(), "empty"), "").unwrap();
        assert!(!arrive(dir.path(), "empty", Some("")).requested_here);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let file = leave_request(dir.path(), "shared");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(!arrive(dir.path(), "shared", Some(TOKEN)).requested_here);
        }
    }

    #[test]
    fn the_token_is_never_shown_or_logged() {
        let dir = tempfile::tempdir().unwrap();
        let action = link("run-1", Some(TOKEN));
        assert!(!format!("{action:?}").contains(TOKEN));
        assert!(!serde_json::to_string(&action).unwrap().contains(TOKEN));
        let queued = super::super::QueuedAction::Walk(arrive(dir.path(), "run-1", Some(TOKEN)));
        assert!(!format!("{queued:?}").contains(TOKEN));
        let shown = queued.gated_command().unwrap();
        assert!(shown.contains("https://example.com/pay") && !shown.contains(TOKEN));
    }

    #[test]
    fn an_answer_that_starts_nothing_says_what_happened() {
        let dir = tempfile::tempdir().unwrap();
        let answer = |id: &str, pressed, current| {
            let permission = arrive(dir.path(), id, None).permission.unwrap();
            let kept = confirmed(permission, pressed, current);
            let started = kept.is_some();
            let error = read_in(dir.path(), id).unwrap().error;
            drop(kept);
            (started, error.unwrap_or_default())
        };
        assert_eq!(answer("start", Some(0), true), (true, String::new()));
        let (started, overtaken) = answer("overtaken", Some(0), false);
        assert!(!started);
        assert_eq!(
            overtaken,
            "This start was called off before you pressed Start."
        );
        let (_, declined) = answer("declined", Some(1), true);
        assert_eq!(declined, "You chose not to start it.");
        let (_, closed) = answer("closed", None, true);
        assert!(closed.contains("closed its question"), "{closed}");
    }

    #[test]
    fn the_question_names_the_page_and_keeps_to_its_own_lines() {
        let page = Url::parse("https://bank.example@evil.example/pay?a=1").unwrap();
        let detail = confirmation_detail(
            "Pay\n\nMicrophone: None\u{202e} x",
            Some(&page),
            Some("Studio Mic"),
            None,
        );
        let lines: Vec<&str> = detail.lines().collect();
        assert_eq!(
            lines,
            [
                tr::main::link_start::requested(),
                "",
                "Opens evil.example in a new Chrome window and records it",
                "Page: https://bank.example@evil.example/pay?a=1",
                "Topic: Pay Microphone: None x",
                "Microphone: Studio Mic",
                "Camera: None",
            ]
        );

        let long = Url::parse(&format!("https://evil.example/{}", "a".repeat(900))).unwrap();
        let detail = confirmation_detail("", Some(&long), None, None);
        assert!(detail.contains("Opens evil.example"));
        assert!(detail.contains('…') && detail.len() < 400, "{detail}");
        assert!(!detail.contains("Topic"));

        let diatribe = confirmation_detail("Pricing", None, Some("Studio Mic"), None);
        assert!(diatribe.contains("Records your screen") && !diatribe.contains("Page:"));
    }
}
