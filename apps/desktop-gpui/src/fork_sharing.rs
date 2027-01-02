use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use cap_cloud_sharing::SharingClient;
use cap_project::{RecordingMeta, SharingMeta};

use crate::upload::{ScreenshotShareOutcome, UploadResult, UploadedItem};

pub fn enabled() -> bool {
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

/// The links a recording had before its video changed, oldest first. People still have them, so
/// they work until they are revoked. A file of its own: saving `recording-meta.json` drops what
/// upstream's types do not know.
const EARLIER_LINKS: &str = ".earlier-links.json";

/// Every link of this recording once, the current one last.
fn links(project_path: &Path, current: Option<SharingMeta>) -> Result<Vec<SharingMeta>, String> {
    let unreadable = "Could not read the earlier links of this recording.";
    let mut links: Vec<SharingMeta> = match std::fs::read(project_path.join(EARLIER_LINKS)) {
        Ok(saved) => serde_json::from_slice(&saved).map_err(|_| unreadable)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return Err(unreadable.into()),
    };
    if let Some(current) = current.filter(|current| cap_cloud_sharing::is_owned_link(&current.link))
    {
        links.retain(|link| link.id != current.id);
        links.push(current);
    }
    Ok(links)
}

fn save_earlier_links(project_path: &Path, links: &[SharingMeta]) -> std::io::Result<()> {
    let file = project_path.join(EARLIER_LINKS);
    if links.is_empty() {
        return match std::fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let new = project_path.join(".earlier-links.json.new");
    std::fs::write(&new, serde_json::to_vec(links)?)?;
    std::fs::rename(new, file)
}

pub async fn revoke_recording(project_path: PathBuf) -> Result<(), String> {
    revoke_links(&SharingClient::configured()?, &project_path).await
}

/// Ends every link of this recording. Those that still work stay with it, the newest as its
/// current link, so that revoking again goes on from there.
async fn revoke_links(client: &SharingClient, project_path: &Path) -> Result<(), String> {
    let mut meta = RecordingMeta::load_for_project(project_path)
        .map_err(|_| "Could not read this recording.")?;
    let links = links(project_path, meta.sharing.take())?;
    if links.is_empty() {
        return Err("This recording has no sharing link.".into());
    }
    let mut live = Vec::new();
    let mut reason = String::new();
    for link in links {
        let revoked = if client.owns(&link.link) {
            client.revoke(&link.id).await
        } else {
            Err(
                "Select the server that owns this link in Sharing settings before revoking it."
                    .into(),
            )
        };
        if let Err(error) = revoked {
            reason = error;
            live.push(link);
        }
    }
    let left = live.len();
    meta.sharing = live.pop();
    // In this order a crash in between forgets no link.
    let saved = meta.save_for_project().is_ok() && save_earlier_links(project_path, &live).is_ok();
    match left {
        0 if saved => Ok(()),
        0 => Err("Link revoked, but its local metadata could not be updated.".into()),
        1 => Err(format!(
            "{reason} 1 link of this recording still works. Revoke again to end it."
        )),
        _ => Err(format!(
            "{reason} {left} links of this recording still work. Revoke again to end them."
        )),
    }
}

/// The same video gets the link it already has. A changed one gets a new link, and the earlier
/// ones go on working for the people who have them.
async fn share_video(
    client: &SharingClient,
    project_path: &Path,
    progress: impl Fn(f64),
    cancel: &AtomicBool,
) -> Result<String, String> {
    let mut meta = RecordingMeta::load_for_project(project_path)
        .map_err(|_| "Could not read this recording.")?;
    let video = meta.output_path();
    let content_hash = content_hash(video.clone()).await;
    let current = meta.sharing.take();
    // Links made before the hash was saved have only the size to go by.
    if let Some(current) = &current
        && client.owns(&current.link)
        && (current.content_hash.is_none() || current.content_hash == content_hash)
        && let Ok(file) = std::fs::metadata(&video)
        && client.is_live(&current.link, file.len()).await?
    {
        progress(1.0);
        return Ok(current.link.clone());
    }
    let earlier = links(project_path, current)?;
    let item = client
        .upload_file(&video, &meta.pretty_name, "video/mp4", progress, cancel)
        .await?;
    meta.sharing = Some(SharingMeta {
        id: item.id.clone(),
        link: item.link.clone(),
        content_hash,
    });
    meta.upload = None;
    if save_earlier_links(project_path, &earlier).is_err() || meta.save_for_project().is_err() {
        return Err(match client.revoke(&item.id).await {
            Ok(()) => "The link could not be saved locally, so the new share was revoked. Your source recording is safe.".into(),
            Err(_) => format!("The link could not be saved locally. Revoke share {} on your configured server; your source recording is safe.", item.id),
        });
    }
    crate::automation::upload_completed(project_path, None, None);
    Ok(item.link)
}

async fn content_hash(video: PathBuf) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        use sha2::Digest as _;
        let mut hash = sha2::Sha256::new();
        std::io::copy(&mut std::fs::File::open(video).ok()?, &mut hash).ok()?;
        Some(format!("video-sha256:{:x}", hash.finalize()))
    })
    .await
    .ok()?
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
        net::{Ipv4Addr, TcpListener},
        sync::{Arc, Mutex},
    };

    use super::*;

    #[derive(Default)]
    struct Shares {
        /// Size by id.
        live: BTreeMap<String, usize>,
        /// Ids the server fails to revoke.
        stuck: BTreeSet<String>,
    }

    impl Shares {
        fn ids(&self) -> Vec<String> {
            self.live.keys().cloned().collect()
        }
    }

    fn server() -> (SharingClient, Arc<Mutex<Shares>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let shares = Arc::<Mutex<Shares>>::default();
        let server = shares.clone();
        std::thread::spawn(move || {
            let mut made = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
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
                let (status, body, length) = match (method, path.rsplit('/').next().unwrap()) {
                    ("POST", "shares") => {
                        made += 1;
                        let id = format!("{port:08x}-0000-0000-0000-{made:012}");
                        let key = "a".repeat(64);
                        let body = format!(
                            r#"{{"id":"{id}","partSize":8388608,"sharePath":"/s/{id}#{key}"}}"#
                        );
                        (200, body, None)
                    }
                    ("PUT", _) => {
                        server.lock().unwrap().live.insert(id, body.len());
                        (200, r#"{"partNumber":1,"etag":"part"}"#.into(), None)
                    }
                    ("POST", "complete") => (200, format!(r#"{{"id":"{id}","ready":true}}"#), None),
                    ("HEAD", "media") => match server.lock().unwrap().live.get(&id) {
                        Some(size) => (200, String::new(), Some(*size)),
                        None => (404, String::new(), None),
                    },
                    ("DELETE", _) if server.lock().unwrap().stuck.contains(&id) => {
                        (500, String::new(), None)
                    }
                    ("DELETE", _) => match server.lock().unwrap().live.remove(&id) {
                        Some(_) => (204, String::new(), None),
                        None => (404, String::new(), None),
                    },
                    _ => (400, String::new(), None),
                };
                let length = length.unwrap_or(body.len());
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} Answer\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                );
            }
        });
        let settings = cap_cloud_sharing::Settings {
            enabled: true,
            endpoint,
            ..Default::default()
        };
        let client = SharingClient::with_credentials(settings, "synthetic".into()).unwrap();
        (client, shares)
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

    fn edit(project: &Path, video: &[u8]) {
        std::fs::write(project.join("content/output.mp4"), video).unwrap();
    }

    /// The ids of every link the recording knows, the current one last.
    fn known(project: &Path) -> Vec<String> {
        let links = links(project, saved(project)).unwrap();
        links.into_iter().map(|link| link.id).collect()
    }

    #[tokio::test]
    async fn sharing_the_same_video_again_gives_the_link_it_has() {
        let (client, shares) = server();
        let project = recording(b"video");
        let first = share(&client, project.path()).await.unwrap();
        assert_eq!(share(&client, project.path()).await.unwrap(), first);
        assert_eq!(saved(project.path()).unwrap().link, first);
        assert_eq!(shares.lock().unwrap().live.len(), 1);
        assert_eq!(known(project.path()).len(), 1);

        // A link made before the hash was saved.
        let mut meta = RecordingMeta::load_for_project(project.path()).unwrap();
        meta.sharing.as_mut().unwrap().content_hash = None;
        meta.save_for_project().unwrap();
        assert_eq!(share(&client, project.path()).await.unwrap(), first);

        // Revoked elsewhere or expired.
        shares.lock().unwrap().live.clear();
        let second = share(&client, project.path()).await.unwrap();
        assert_ne!(second, first);
        assert_eq!(saved(project.path()).unwrap().link, second);
        assert_eq!(shares.lock().unwrap().live.len(), 1);
    }

    #[tokio::test]
    async fn an_edited_video_gets_a_new_link_and_revoking_ends_both() {
        let (client, shares) = server();
        let project = recording(b"video");
        let first = share(&client, project.path()).await.unwrap();
        // As long as the first, so its size says nothing.
        edit(project.path(), b"other");
        let second = share(&client, project.path()).await.unwrap();
        assert_ne!(second, first);
        assert_eq!(saved(project.path()).unwrap().link, second);
        let both = shares.lock().unwrap().ids();
        assert_eq!(both.len(), 2, "people still have the first link");
        assert_eq!(known(project.path()), both);

        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
        assert!(known(project.path()).is_empty());
        assert!(!project.path().join(EARLIER_LINKS).exists());
    }

    #[tokio::test]
    async fn a_link_that_cannot_be_revoked_waits_for_the_next_try() {
        let (client, shares) = server();
        let project = recording(b"one");
        for video in [b"one", b"two", b"six"] {
            edit(project.path(), video);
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
        assert_eq!(
            saved(project.path()).unwrap().id,
            ids[1],
            "Revoke stays on offer"
        );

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
    async fn a_recording_from_before_earlier_links_were_kept_is_revoked_as_ever() {
        let (client, shares) = server();
        let project = recording(b"video");
        share(&client, project.path()).await.unwrap();
        assert!(!project.path().join(EARLIER_LINKS).exists());
        revoke_links(&client, project.path()).await.unwrap();
        assert!(shares.lock().unwrap().live.is_empty());
        assert_eq!(
            revoke_links(&client, project.path()).await.unwrap_err(),
            "This recording has no sharing link."
        );

        // The server has forgotten it, as after its last day.
        share(&client, project.path()).await.unwrap();
        shares.lock().unwrap().live.clear();
        revoke_links(&client, project.path()).await.unwrap();
        assert!(known(project.path()).is_empty());
    }

    #[tokio::test]
    async fn a_link_is_known_once_and_none_is_forgotten() {
        let (client, shares) = server();
        let project = recording(b"video");
        share(&client, project.path()).await.unwrap();
        // The app stopped after the earlier links were saved and before the new one was.
        let current = saved(project.path()).unwrap();
        save_earlier_links(project.path(), std::slice::from_ref(&current)).unwrap();
        assert_eq!(known(project.path()), [current.id]);
        edit(project.path(), b"other");
        share(&client, project.path()).await.unwrap();
        assert_eq!(known(project.path()), shares.lock().unwrap().ids());

        std::fs::write(project.path().join(EARLIER_LINKS), "not a list").unwrap();
        edit(project.path(), b"third");
        let unreadable = "Could not read the earlier links of this recording.";
        for result in [
            share(&client, project.path()).await.map(drop),
            revoke_links(&client, project.path()).await,
        ] {
            assert_eq!(result.unwrap_err(), unreadable);
        }
        assert_eq!(shares.lock().unwrap().live.len(), 2);
    }

    #[tokio::test]
    async fn a_link_of_another_server_is_kept_until_that_server_is_chosen() {
        let (elsewhere, theirs) = server();
        let (client, ours) = server();
        let project = recording(b"video");
        let first = share(&elsewhere, project.path()).await.unwrap();
        let second = share(&client, project.path()).await.unwrap();
        assert_ne!(second, first);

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
