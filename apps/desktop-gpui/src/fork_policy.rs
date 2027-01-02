pub const FORK: bool = cfg!(feature = "ux-walk");

/// Whether shares go to the person's own sharing server instead of upstream's
/// cloud. Upstream's tests keep upstream's answer.
pub const OWN_SHARING: bool = FORK && !cfg!(test);

/// What a request to upstream's API is answered with under [`OWN_SHARING`].
pub const UPSTREAM_REQUEST_REFUSED: &str = "Choose your sharing server in Settings → Sharing.";

/// Whether an edited screenshot is uploaded again behind the link it already
/// has. Our sharing server makes a new link for every upload, and nothing is
/// shared without being asked for. Upstream's tests keep upstream's answer.
pub const LINKS_FOLLOW_EDITS: bool = !FORK || cfg!(test);

/// Whether upstream's Notes (meeting notes, calendar, Ask) is offered. Its
/// summaries, sharing and trial run on upstream's cloud behind an upstream
/// account and paid plan. Upstream's tests keep upstream's answer.
pub const NOTES: bool = !FORK || cfg!(test);

/// [`NOTES`] at each door into it: the menu bar, and the functions that open its windows or start
/// it, so a caller nobody thought of finds them closed too. A test closes them as the fork does.
pub fn notes() -> bool {
    #[cfg(test)]
    if TEST_NOTES_OFF.get() {
        return false;
    }
    NOTES
}

#[cfg(test)]
thread_local! {
    pub static TEST_NOTES_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether Settings offers to connect coding agents to the `mcp` server of
/// upstream's command line, which this fork's command line leaves out.
/// Upstream's tests keep upstream's answer.
pub const MCP_SERVER: bool = !FORK || cfg!(test);

/// Whether new Studio recordings zoom in on clicks when nothing is saved. The
/// fork leaves that to the person, as it did before upstream turned it on.
pub const AUTO_ZOOM_ON_CLICKS: bool = !FORK;

pub const fn link(upstream: &'static str, fork: &'static str) -> &'static str {
    if FORK { fork } else { upstream }
}

pub fn upstream_only<T>(build: impl FnOnce() -> T) -> Option<T> {
    (!FORK).then(build)
}
