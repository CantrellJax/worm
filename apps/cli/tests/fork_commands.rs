//! The commands this fork's command line has and the ones it leaves out, which `cli.rs` covers
//! together for upstream's build.
#![cfg(feature = "ux-walk")]

use std::{
    path::Path,
    process::{Command, Output, Stdio},
};

use serde_json::Value;

const KEPT: [&str; 14] = [
    "agents",
    "automations",
    "desktop",
    "doctor",
    "export",
    "guide",
    "project",
    "record",
    "recordings",
    "screenshot",
    "sharing",
    "targets",
    "upload",
    "walk",
];
const LEFT_OUT: [&str; 10] = [
    "account",
    "analytics",
    "auth",
    "caps",
    "developers",
    "jobs",
    "library",
    "mcp",
    "notifications",
    "organizations",
];

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cap"))
        .args(args)
        .output()
        .expect("the command line runs")
}

#[test]
fn help_lists_the_commands_this_build_has() {
    let output = run(&["--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    let listed: Vec<&str> = help
        .lines()
        .skip_while(|line| *line != "Commands:")
        .skip(1)
        .take_while(|line| !line.trim().is_empty())
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    for command in KEPT {
        assert!(listed.contains(&command), "{command}: {listed:?}");
        assert!(run(&[command, "--help"]).status.success(), "{command}");
    }
    for command in LEFT_OUT {
        assert!(!listed.contains(&command), "{command}: {listed:?}");
        let refused = run(&[command]);
        assert_eq!(refused.status.code(), Some(2), "{command}");
        assert!(String::from_utf8_lossy(&refused.stderr).contains("unrecognized subcommand"));
    }
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("{error}: {}", String::from_utf8_lossy(&output.stderr));
    })
}

#[cfg(unix)]
#[test]
fn recordings_list_reads_the_isolated_profile_or_the_folder_it_is_given() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let local = home.join("isolated/recordings/local.cap");
    let redirected = home.join("redirected/redirected.cap");
    for project in [&local, &redirected] {
        std::fs::create_dir_all(project).unwrap();
        std::fs::write(
            project.join("recording-meta.json"),
            r#"{"pretty_name":"Test","display":{"path":"content/display.mp4","fps":30}}"#,
        )
        .unwrap();
    }
    let list = |profile: &str, recordings: Option<&Path>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cap"));
        command
            .args(["recordings", "list", "--json"])
            .env("HOME", home)
            .env("CAP_GPUI_APP_DATA_DIR", home.join(profile))
            .env_remove("CAP_GPUI_RECORDINGS_DIR");
        if let Some(recordings) = recordings {
            command.env("CAP_GPUI_RECORDINGS_DIR", recordings);
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        let rows = json(&output);
        let paths: Vec<String> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["path"].as_str().unwrap().to_string())
            .collect();
        paths
    };
    assert_eq!(list("isolated", None), [local.to_str().unwrap()]);
    assert_eq!(
        list("isolated", redirected.parent()),
        [redirected.to_str().unwrap()]
    );
    assert!(list("missing", None).is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn rules_come_only_from_the_settings_of_the_app_this_belongs_to() {
    let home = tempfile::tempdir().unwrap();
    let settings = |app: &str| {
        let folder = home.path().join("Library/Application Support").join(app);
        std::fs::create_dir_all(&folder).unwrap();
        folder.join("store")
    };
    let rule = |name: &str| {
        serde_json::json!({
            "forkEarlierAutomations": { "settled": true },
            "automations": { "version": 1, "forkRunsRules": true, "rules": [
                { "id": name, "name": name, "enabled": true, "trigger": "screenshotTaken",
                  "actions": [{ "type": "openFile" }] }
            ] }
        })
        .to_string()
    };
    let listed = || {
        let output = Command::new(env!("CARGO_BIN_EXE_cap"))
            .args(["automations", "list", "--json"])
            .env("HOME", home.path())
            .env_remove("CAP_GPUI_APP_DATA_DIR")
            .output()
            .unwrap();
        assert!(output.status.success());
        json(&output)["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| rule["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    std::fs::write(settings(fork_brand::DEV_BUNDLE_ID), rule("development")).unwrap();
    assert!(listed().is_empty(), "the app has no settings file");
    let own = settings(fork_brand::BUNDLE_ID);
    std::fs::write(&own, "{ cut short").unwrap();
    assert!(listed().is_empty(), "the app's settings file is unreadable");
    std::fs::write(&own, rule("own")).unwrap();
    assert_eq!(listed(), ["own"]);
}

#[test]
fn the_guide_describes_the_project_commands() {
    let guide = json(&run(&["guide", "--json"]));
    let commands = guide["commands"].to_string();
    for name in [
        "project edit",
        "project undo",
        "project frame",
        "project effects",
        "project asset",
        "project activity",
        "--window-only",
    ] {
        assert!(commands.contains(name), "{name}");
    }
}

#[test]
fn agents_install_shows_its_changes_and_makes_none_unasked() {
    let home = tempfile::tempdir().unwrap();
    let codex_home = home.path().join(".codex");
    let install = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cap"))
            .args(["agents", "install", "--target", "codex"])
            .args(["--component", "skill", "--format", "json"])
            .args(flags)
            .env("HOME", home.path())
            .env("CODEX_HOME", &codex_home)
            .env_remove("CAP_GPUI_APP_DATA_DIR")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let output = install(&["--dry-run", "--yes"]);
    assert!(output.status.success());
    let plan = json(&output);
    assert_eq!(plan["target"], "codex");
    assert_eq!(plan["dryRun"], true);
    assert_eq!(plan["applied"], false);
    let changes = plan["changes"].as_array().unwrap();
    assert!(!changes.is_empty());
    assert!(changes.iter().all(|change| change["component"] == "skill"));
    assert!(!codex_home.exists());

    let output = install(&[]);
    assert_eq!(output.status.code(), Some(1));
    let refused = json(&output);
    assert!(refused["error"].as_str().unwrap().contains("--yes"));
    assert!(!codex_home.exists());
}
