use gpui::App;

#[cfg(target_os = "macos")]
use super::{IconState, TrayItem};
use crate::main_window::Mode;

fn editor_open(cx: &App) -> bool {
    crate::session::RecordingSession::global(cx)
        .read(cx)
        .editor_recording_target()
        .is_some()
}

#[cfg(target_os = "macos")]
pub(super) fn icon_png(state: IconState) -> &'static [u8] {
    if !crate::fork_policy::FORK {
        return super::icon_png(state);
    }
    match state {
        IconState::Idle => include_bytes!("../../assets/tray/tray-default-icon-ux-walk.png"),
        IconState::Recording => {
            include_bytes!("../../assets/tray/tray-default-icon-ux-walk-recording.png")
        }
        IconState::Paused => {
            include_bytes!("../../assets/tray/tray-default-icon-ux-walk-paused.png")
        }
    }
}

/// What the menu bar calls the mode: a selected walk records in Studio but is
/// not Studio to the person who picked it.
#[cfg(target_os = "macos")]
pub(super) fn status_name(mode: Mode) -> &'static str {
    if mode == Mode::Studio && crate::store::ux_walk_selected() {
        crate::mode_choice::ModeChoice::UxWalk.display_name()
    } else {
        super::mode_name(mode)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn tooltip(mode: Mode, state: IconState) -> String {
    let text = super::tooltip(mode, state, None);
    fork_brand::text(&text.replace(super::mode_name(mode), status_name(mode)))
}

pub(super) fn menu_mode(mode: Mode, cx: &App) -> Mode {
    let editor_open = editor_open(cx);
    #[cfg(target_os = "macos")]
    WALK_PILL_SHOWN.set(!editor_open && crate::store::ux_walk_selected());
    if editor_open { Mode::Studio } else { mode }
}

#[cfg(target_os = "macos")]
thread_local! {
    static WALK_PILL_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pill {
    Mode(Mode),
    UxWalk,
}

#[cfg(target_os = "macos")]
pub(super) type Pills = std::sync::LazyLock<Vec<(Pill, TrayItem)>>;

#[cfg(target_os = "macos")]
impl PartialEq<Mode> for Pill {
    fn eq(&self, mode: &Mode) -> bool {
        *self == Pill::Mode(*mode)
    }
}

#[cfg(target_os = "macos")]
impl From<Pill> for Mode {
    fn from(pill: Pill) -> Self {
        match pill {
            Pill::Mode(mode) => mode,
            Pill::UxWalk => Mode::Studio,
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn picker_pills(modes: &[(Mode, TrayItem)]) -> Vec<(Pill, TrayItem)> {
    modes
        .iter()
        .map(|(mode, item)| (Pill::Mode(*mode), item.clone()))
        .chain([(Pill::UxWalk, TrayItem::StartWalkthrough)])
        .collect()
}

#[cfg(target_os = "macos")]
pub(super) fn shown_pill(mode: Mode) -> Pill {
    if WALK_PILL_SHOWN.get() {
        Pill::UxWalk
    } else {
        Pill::Mode(mode)
    }
}

#[cfg(target_os = "macos")]
pub(super) fn mode_name(pill: Pill) -> &'static str {
    match pill {
        Pill::Mode(mode) => super::mode_name(mode),
        Pill::UxWalk => crate::mode_choice::ModeChoice::UxWalk.display_name(),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn mode_heading(pill: Pill) -> &'static str {
    match pill {
        Pill::Mode(mode) => super::mode_heading(mode),
        Pill::UxWalk => fork_brand::WALK_MODE_NAME,
    }
}

#[cfg(target_os = "macos")]
pub(super) fn mode_picker_icon(pill: Pill) -> Option<Vec<u8>> {
    match pill {
        Pill::Mode(mode) => super::mode_picker_icon(mode),
        Pill::UxWalk => super::svg_icon_png(
            include_bytes!("../../assets/icons/ux-walk.svg"),
            super::PICKER_ICON_SIZE,
        ),
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    const UPSTREAM_PILLS: [(Mode, TrayItem); 3] = [
        (Mode::Instant, TrayItem::ModeInstant),
        (Mode::Studio, TrayItem::ModeStudio),
        (Mode::Screenshot, TrayItem::ModeScreenshot),
    ];

    #[test]
    fn the_walk_pill_follows_the_upstream_mode_pills() {
        let pills = picker_pills(&UPSTREAM_PILLS);
        assert_eq!(
            pills,
            vec![
                (Pill::Mode(Mode::Instant), TrayItem::ModeInstant),
                (Pill::Mode(Mode::Studio), TrayItem::ModeStudio),
                (Pill::Mode(Mode::Screenshot), TrayItem::ModeScreenshot),
                (Pill::UxWalk, TrayItem::StartWalkthrough),
            ]
        );
    }

    #[test]
    fn the_walk_pill_is_labelled_and_drawn() {
        assert_eq!(mode_name(Pill::UxWalk), fork_brand::WALK_MODE_NAME);
        assert_eq!(mode_heading(Pill::UxWalk), fork_brand::WALK_MODE_NAME);
        assert!(mode_picker_icon(Pill::UxWalk).is_some());
        for mode in [Mode::Instant, Mode::Studio, Mode::Screenshot] {
            assert_eq!(mode_name(Pill::Mode(mode)), super::super::mode_name(mode));
            assert_eq!(
                mode_heading(Pill::Mode(mode)),
                super::super::mode_heading(mode)
            );
        }
    }

    #[test]
    fn the_walk_pill_records_in_studio_and_is_not_studio() {
        assert_eq!(Mode::from(Pill::UxWalk), Mode::Studio);
        assert!(Pill::UxWalk != Mode::Studio);
        assert!(Pill::Mode(Mode::Studio) == Mode::Studio);
    }

    #[test]
    fn a_selected_walk_selects_the_walk_pill() {
        WALK_PILL_SHOWN.set(true);
        assert_eq!(shown_pill(Mode::Studio), Pill::UxWalk);
        WALK_PILL_SHOWN.set(false);
        assert_eq!(shown_pill(Mode::Studio), Pill::Mode(Mode::Studio));
        assert_eq!(shown_pill(Mode::Instant), Pill::Mode(Mode::Instant));
    }
}
