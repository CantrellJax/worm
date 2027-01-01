//! The commands this fork's command line has and the ones it leaves out, which `cli.rs` covers
//! together for upstream's build.
#![cfg(feature = "ux-walk")]

use std::process::{Command, Output};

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
