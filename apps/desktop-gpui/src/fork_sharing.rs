use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError, atomic::AtomicBool},
};

use cap_cloud_sharing::SharingClient;
use cap_project::{RecordingMeta, SharingMeta};

use crate::upload::{ScreenshotShareOutcome, UploadResult, UploadedItem};

#[cfg(test)]
thread_local! {
    /// A sharing server is set up, whatever the settings on this computer say.
    pub(crate) static TEST_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn enabled() -> bool {
    #[cfg(test)]
    if TEST_ENABLED.get() {
        return true;
    }
    cap_cloud_sharing::load().is_ok_and(|settings| settings.enabled)
}

pub async fn share_exported_video(
    project_path: PathBuf,
    progress: impl Fn(f64),
    cancel: std::sync::Arc<AtomicBool>,
) -> Result<UploadResult, String> {
    if !enabled() {
        return Ok(UploadResult::NotAuthenticated);
    }
    let client = SharingClient::configured()?;
    share_video(&client, &project_path, progress, &cancel)
        .await
        .map(UploadResult::Success)
}

/// Every link of this recording, oldest first. People have them, so they work until they are
/// revoked. `recording-meta.json` holds the newest only, and the editor can save a copy of it that
/// it read before a share.
const LINKS: &str = ".sharing-links.json";

/// Held while links are read, changed and saved, never while a server is asked.
static CHANGING_LINKS: Mutex<()> = Mutex::new(());

fn read_links(project_path: &Path) -> Result<(RecordingMeta, Vec<SharingMeta>), String> {
    let meta = RecordingMeta::load_for_project(project_path)
        .map_err(|_| "Could not read this recording.")?;
    let unreadable = "Could not read the sharing links of this recording.";
    let mut links: Vec<SharingMeta> = match std::fs::read(project_path.join(LINKS)) {
        Ok(saved) => serde_json::from_slice(&saved).map_err(|_| unreadable)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return Err(unreadable.into()),
    };
    // Recordings shared by an older version have no list.
    if let Some(current) = &meta.sharing
        && cap_cloud_sharing::is_owned_link(&current.link)
        && links.iter().all(|link| link.id != current.id)
    {
        links.push(current.clone());
    }
    Ok((meta, links))
}

fn save_links(project_path: &Path, links: &[SharingMeta]) -> std::io::Result<()> {
    let new = project_path.join(".sharing-links.json.new");
    std::fs::write(&new, serde_json::to_vec(links)?)?;
    std::fs::rename(new, project_path.join(LINKS))
}

/// Changes the recording as it is now, not as it was before a server was asked, and says how many
/// links it has left.
fn change_links(
    project_path: &Path,
    change: impl FnOnce(&mut RecordingMeta, &mut Vec<SharingMeta>),
) -> Result<usize, String> {
    let _changing = CHANGING_LINKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let (mut meta, mut links) = read_links(project_path)?;
    change(&mut meta, &mut links);
    let unsaved = "Could not save the sharing links of this recording.";
    save_links(project_path, &links).map_err(|_| unsaved)?;
    meta.sharing = links.last().cloned();
    meta.save_for_project().map_err(|_| unsaved)?;
    Ok(links.len())
}

pub async fn revoke_recording(project_path: PathBuf) -> Result<(), String> {
    revoke_links(&SharingClient::configured()?, &project_path).await
}

/// Ends every link of this recording. Those that still work stay with it for the next try.
async fn revoke_links(client: &SharingClient, project_path: &Path) -> Result<(), String> {
    let (_, links) = read_links(project_path)?;
    if links.is_empty() {
        return Err("This recording has no sharing link.".into());
    }
    let mut ended = Vec::new();
    let mut failed = None;
    for link in &links {
        let revoked = if client.owns(&link.link) {
            client.revoke(&link.id).await
        } else {
            Err(
                "Select the server that owns this link in Sharing settings before revoking it."
                    .into(),
            )
        };
        match revoked {
            Ok(()) => ended.push(&link.id),
            Err(error) => failed = Some(error),
        }
    }
    let left = match change_links(project_path, |_, links| {
        links.retain(|link| !ended.contains(&&link.id));
    }) {
        Ok(left) => left,
        Err(_) if failed.is_none() => {
            return Err("Link revoked, but its local metadata could not be updated.".into());
        }
        Err(_) => links.len() - ended.len(),
    };
    let reason = failed.unwrap_or("This recording was shared again meanwhile.".into());
    match left {
        0 => Ok(()),
        1 => Err(format!(
            "{reason} 1 link of this recording still works. Revoke again to end it."
        )),
        _ => Err(format!(
            "{reason} {left} links of this recording still work. Revoke again to end them."
        )),
    }
}

async fn share_video(
    client: &SharingClient,
    project_path: &Path,
    progress: impl Fn(f64),
    cancel: &AtomicBool,
) -> Result<String, String> {
    let (meta, _) = read_links(project_path)?;
    let edit = cap_export::shown_edit::exported(&meta);
    let item = client
        .upload_file(
            &meta.output_path(),
            &meta.pretty_name,
            "video/mp4",
            progress,
            cancel,
        )
        .await?;
    let shared = SharingMeta {
        id: item.id.clone(),
        link: item.link.clone(),
        content_hash: edit,
    };
    let saved = change_links(project_path, |meta, links| {
        meta.upload = None;
        links.push(shared);
    });
    if saved.is_err() {
        return Err(match client.revoke(&item.id).await {
            Ok(()) => "The link could not be saved locally, so the new share was revoked. Your source recording is safe.".into(),
            Err(_) => format!("The link could not be saved locally. Revoke share {} on your configured server; your source recording is safe.", item.id),
        });
    }
    crate::automation::upload_completed(project_path, None, None);
    Ok(item.link)
}

pub async fn share_rendered_screenshot(
    image_bytes: Vec<u8>,
    content_type: &str,
    name: Option<String>,
) -> Result<ScreenshotShareOutcome, String> {
    if !enabled() {
        return Ok(ScreenshotShareOutcome::NotAuthenticated);
    }
    let client = SharingClient::configured()?;
    let path = std::env::temp_dir().join(format!(
        "{}-share-{}",
        fork_brand::SLUG,
        crate::store::new_uuid_v4()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    use std::io::Write as _;
    options
        .open(&path)
        .and_then(|mut file| file.write_all(&image_bytes))
        .map_err(|_| "Could not prepare the screenshot for sharing.")?;
    let cancel = AtomicBool::new(false);
    let result = client
        .upload_file(
            &path,
            name.as_deref()
                .unwrap_or(fork_brand::text_static("Cap screenshot")),
            content_type,
            |_| {},
            &cancel,
        )
        .await;
    let _ = std::fs::remove_file(path);
    result.map(|item| {
        ScreenshotShareOutcome::Uploaded(UploadedItem {
            id: item.id,
            link: item.link,
        })
    })
}

/// Our sharing server never replaces what a link shows: the image that took
/// its place has a link of its own, and the one nobody was given goes away.
pub async fn revoke_replaced(id: String) {
    let revoked = match SharingClient::configured() {
        Ok(client) => client.revoke(&id).await,
        Err(error) => Err(error),
    };
    if let Err(error) = revoked {
        tracing::warn!(%error, "revoking a replaced screenshot share failed");
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        io::{BufRead as _, BufReader, Read as _, Write as _},
        net::{Ipv4Addr, TcpListener, TcpStream},
        sync::Arc,
    };

    use super::*;

    #[derive(Default)]
    struct Shares {
        /// Size by id.
        live: BTreeMap<String, usize>,
        /// Ids the server fails to revoke.
        stuck: BTreeSet<String>,
        made: usize,
        /// Runs once, while a revoke waits for its answer.
        during_revoke: Option<Box<dyn FnOnce() + Send>>,
    }

    impl Shares {
        fn ids(&self) -> Vec<String> {
            self.live.keys().cloned().collect()
        }
    }

    fn server() -> (Arc<SharingClient>, Arc<Mutex<Shares>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let shares = Arc::<Mutex<Shares>>::default();
        let server = shares.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (stream, server) = (stream.unwrap(), server.clone());
                std::thread::spawn(move || answer(stream, port, &server));
            }
        });
        let settings = cap_cloud_sharing::Settings {
            enabled: true,
            endpoint: format!("http://127.0.0.1:{port}"),
            ..Default::default()
        };
        let client = SharingClient::with_credentials(settings, "synthetic".into()).unwrap();
        (Arc::new(client), shares)
    }

    fn answer(mut stream: TcpStream, port: u16, server: &Mutex<Shares>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut words = first.split_whitespace();
        let (method, path) = (words.next().unwrap(), words.next().unwrap());
        let id = path.split('/').nth(4).unwrap_or_default().to_string();
        if method == "DELETE" {
            let meanwhile = server.lock().unwrap().during_revoke.take();
            if let Some(meanwhile) = meanwhile {
                meanwhile();
            }
        }
        let mut shares = server.lock().unwrap();
        let (status, body, length) = match (method, path.rsplit('/').next().unwrap()) {
            ("POST", "shares") => {
                shares.made += 1;
                let id = format!("{port:08x}-0000-0000-0000-{:012}", shares.made);
                let key = "a".repeat(64);
                let body =
                    format!(r#"{{"id":"{id}","partSize":8388608,"sharePath":"/s/{id}#{key}"}}"#);
                (200, body, None)
            }
            ("PUT", _) => {
                shares.live.insert(id, body.len());
                (200, r#"{"partNumber":1,"etag":"part"}"#.into(), None)
            }
            ("POST", "complete") => (200, format!(r#"{{"id":"{id}","ready":true}}"#), None),
            ("HEAD", "media") => match shares.live.get(&id) {
                Some(size) => (200, String::new(), Some(*size)),
                None => (404, String::new(), None),
            },
            ("DELETE", _) if shares.stuck.contains(&id) => (500, String::new(), None),
            ("DELETE", _) => match shares.live.remove(&id) {
                Some(_) => (204, String::new(), None),
                None => (404, String::new(), None),
            },
            _ => (400, String::new(), None),
        };
        drop(shares);
        let length = length.unwrap_or(body.len());
        let _ = write!(
            stream,
            "HTTP/1.1 {status} Answer\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
        );
    }

    fn recording(video: &[u8]) -> tempfile::TempDir {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join("content")).unwrap();
        std::fs::write(project.path().join("content/output.mp4"), video).unwrap();
        std::fs::write(
            project.path().join("recording-meta.json"),
            r#"{"pretty_name":"Standup","fps":30,"sample_rate":48000}"#,
        )
        .unwrap();
        project
    }

    async fn share(client: &SharingClient, project: &Path) -> Result<String, String> {
        share_video(client, project, |_| {}, &AtomicBool::new(false)).await
    }

    fn saved(project: &Path) -> Option<SharingMeta> {
        RecordingMeta::load_for_project(project).unwrap().sharing
    }

    /// The ids of every link the recording knows, the current one last.
    fn known(project: &Path) -> Vec<String> {
        let (_, links) = read_links(project).unwrap();
        links.into_iter().map(|link| link.id).collect()
    }

    #[tokio::test]
    async fn every_share_gets_a_link_of_its_own_and_revoking_ends_all() {
        let (client, shares) = server();
        let project = recording(b"video");
        let first = share(&client, project.path()).await.unwrap();
        let second = share(&client, project.path()).await.unwrap();
        assert_ne!(second, first, "the same video too");
        assert_eq!(saved(project.path()).unwrap().link, second);
        let both = shares.lock().unwrap().ids();
        assert_eq!(both.len(), 2, "people still have the first link");
        assert_eq!(known(project.path()), both);

        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
        assert!(known(project.path()).is_empty());
        assert!(saved(project.path()).is_none());
    }

    #[tokio::test]
    async fn a_link_knows_the_edit_it_shows() {
        let (client, _) = server();
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join("output")).unwrap();
        std::fs::write(
            project.path().join("recording-meta.json"),
            r#"{"pretty_name":"Standup","display":{"path":"display.mp4","fps":30}}"#,
        )
        .unwrap();
        let mut edit = cap_project::ProjectConfiguration::default();
        edit.write(project.path()).unwrap();
        let meta = RecordingMeta::load_for_project(project.path()).unwrap();
        std::fs::write(meta.output_path(), b"video").unwrap();
        cap_export::shown_edit::ShownEdit::new(&meta, &edit).note(&meta.output_path());

        let link = share(&client, project.path()).await.unwrap();
        let saved = || crate::recordings_overlay::saved_recording_link(project.path()).unwrap();
        assert_eq!(saved(), Some(link));
        edit.camera.hide = true;
        edit.write(project.path()).unwrap();
        assert_eq!(saved(), None);
    }

    #[tokio::test]
    async fn two_shares_at_once_are_both_known() {
        let (client, shares) = server();
        let project = recording(b"video");
        let (one, other) = tokio::join!(
            share(&client, project.path()),
            share(&client, project.path())
        );
        assert_ne!(one.unwrap(), other.unwrap());
        let mut both = known(project.path());
        both.sort();
        assert_eq!(both.len(), 2);
        assert_eq!(both, shares.lock().unwrap().ids());

        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
    }

    #[test]
    fn links_saved_at_the_same_moment_are_all_known() {
        let project = recording(b"video");
        std::thread::scope(|scope| {
            for thread in 0..8 {
                let project = project.path();
                scope.spawn(move || {
                    for n in 0..4 {
                        let link = SharingMeta {
                            id: format!("{thread}-{n}"),
                            link: String::new(),
                            content_hash: None,
                        };
                        change_links(project, |_, links| links.push(link)).unwrap();
                    }
                });
            }
        });
        assert_eq!(known(project.path()).len(), 32);
    }

    #[tokio::test]
    async fn a_share_that_finishes_during_a_revoke_is_kept() {
        let (client, shares) = server();
        let project = recording(b"video");
        let first = share(&client, project.path()).await.unwrap();
        let (sharing, path) = (client.clone(), project.path().to_path_buf());
        shares.lock().unwrap().during_revoke = Some(Box::new(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(share(&sharing, &path))
                .unwrap();
        }));
        assert_eq!(
            revoke_links(&client, project.path()).await.unwrap_err(),
            "This recording was shared again meanwhile. 1 link of this recording still works. Revoke again to end it."
        );
        let left = shares.lock().unwrap().ids();
        assert_eq!(left.len(), 1);
        assert_eq!(known(project.path()), left);
        let current = saved(project.path()).expect("Revoke stays on offer");
        assert_eq!(current.id, left[0]);
        assert_ne!(current.link, first);

        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
    }

    #[tokio::test]
    async fn a_rename_during_an_upload_is_kept() {
        let (client, _) = server();
        let project = recording(b"video");
        let rename = |_: f64| {
            let mut meta = RecordingMeta::load_for_project(project.path()).unwrap();
            meta.pretty_name = "Planning".into();
            meta.save_for_project().unwrap();
        };
        share_video(&client, project.path(), rename, &AtomicBool::new(false))
            .await
            .unwrap();
        let meta = RecordingMeta::load_for_project(project.path()).unwrap();
        assert_eq!(meta.pretty_name, "Planning");
        assert!(meta.sharing.is_some());
    }

    /// Adding a recording to this one in the editor reads the meta, copies for a while and saves it.
    #[tokio::test]
    async fn a_link_outlives_an_older_meta_saved_over_it() {
        let (client, shares) = server();
        let project = recording(b"video");
        share(&client, project.path()).await.unwrap();
        let older = RecordingMeta::load_for_project(project.path()).unwrap();
        share(&client, project.path()).await.unwrap();
        older.save_for_project().unwrap();
        assert_eq!(known(project.path()), shares.lock().unwrap().ids());

        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
    }

    #[tokio::test]
    async fn a_link_that_cannot_be_revoked_waits_for_the_next_try() {
        let (client, shares) = server();
        let project = recording(b"video");
        for _ in 0..3 {
            share(&client, project.path()).await.unwrap();
        }
        let ids = shares.lock().unwrap().ids();
        assert_eq!(known(project.path()), ids);

        shares.lock().unwrap().stuck = ids[..2].iter().cloned().collect();
        assert_eq!(
            revoke_links(&client, project.path()).await.unwrap_err(),
            "The server could not revoke this link. 2 links of this recording still work. Revoke again to end them."
        );
        assert_eq!(shares.lock().unwrap().ids(), ids[..2]);
        assert_eq!(known(project.path()), ids[..2]);
        let current = saved(project.path()).expect("Revoke stays on offer");
        assert_eq!(current.id, ids[1]);

        shares.lock().unwrap().stuck.remove(&ids[1]);
        assert_eq!(
            revoke_links(&client, project.path()).await.unwrap_err(),
            "The server could not revoke this link. 1 link of this recording still works. Revoke again to end it."
        );
        assert_eq!(known(project.path()), ids[..1]);

        shares.lock().unwrap().stuck.clear();
        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
        assert!(known(project.path()).is_empty());
    }

    #[tokio::test]
    async fn a_recording_shared_by_an_older_version_keeps_its_link() {
        let (client, shares) = server();
        let project = recording(b"video");
        share(&client, project.path()).await.unwrap();
        std::fs::remove_file(project.path().join(LINKS)).unwrap();
        assert_eq!(known(project.path()), shares.lock().unwrap().ids());
        share(&client, project.path()).await.unwrap();
        assert_eq!(known(project.path()), shares.lock().unwrap().ids());

        // The server has forgotten the first, as after its last day.
        let first = known(project.path()).remove(0);
        shares.lock().unwrap().live.remove(&first);
        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
        assert_eq!(
            revoke_links(&client, project.path()).await.unwrap_err(),
            "This recording has no sharing link."
        );
    }

    #[tokio::test]
    async fn a_list_that_cannot_be_read_is_not_written_over() {
        let (client, shares) = server();
        let project = recording(b"video");
        share(&client, project.path()).await.unwrap();
        std::fs::write(project.path().join(LINKS), "not a list").unwrap();
        for result in [
            share(&client, project.path()).await.map(drop),
            revoke_links(&client, project.path()).await,
        ] {
            assert_eq!(
                result.unwrap_err(),
                "Could not read the sharing links of this recording."
            );
        }
        assert_eq!(shares.lock().unwrap().made, 1, "nothing was uploaded");
        assert_eq!(shares.lock().unwrap().live.len(), 1);
    }

    #[tokio::test]
    async fn a_link_of_another_server_is_kept_until_that_server_is_chosen() {
        let (elsewhere, theirs) = server();
        let (client, ours) = server();
        let project = recording(b"video");
        let first = share(&elsewhere, project.path()).await.unwrap();
        share(&client, project.path()).await.unwrap();

        assert_eq!(
            revoke_links(&client, project.path()).await.unwrap_err(),
            "Select the server that owns this link in Sharing settings before revoking it. 1 link of this recording still works. Revoke again to end it."
        );
        assert!(ours.lock().unwrap().live.is_empty());
        assert_eq!(theirs.lock().unwrap().live.len(), 1);
        assert_eq!(saved(project.path()).unwrap().link, first);

        revoke_links(&elsewhere, project.path()).await.unwrap();
        assert!(theirs.lock().unwrap().live.is_empty());
    }
}
