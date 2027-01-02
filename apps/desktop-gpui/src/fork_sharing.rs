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

/// A recording has one link, so that revoking it is the end of it: the same video gets the link it
/// already has, and a changed one a new link in place of the old.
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
    let earlier = meta
        .sharing
        .take()
        .filter(|sharing| client.owns(&sharing.link));
    // Links made before the hash was saved have only the size to go by.
    if let Some(earlier) = &earlier
        && (earlier.content_hash.is_none() || earlier.content_hash == content_hash)
        && let Ok(file) = std::fs::metadata(&video)
        && client.is_live(&earlier.link, file.len()).await?
    {
        progress(1.0);
        return Ok(earlier.link.clone());
    }
    let item = client
        .upload_file(&video, &meta.pretty_name, "video/mp4", progress, cancel)
        .await?;
    meta.sharing = Some(SharingMeta {
        id: item.id.clone(),
        link: item.link.clone(),
        content_hash,
    });
    meta.upload = None;
    if meta.save_for_project().is_err() {
        return Err(match client.revoke(&item.id).await {
            Ok(()) => "The link could not be saved locally, so the new share was revoked. Your source recording is safe.".into(),
            Err(_) => format!("The link could not be saved locally. Revoke share {} on your configured server; your source recording is safe.", item.id),
        });
    }
    crate::automation::upload_completed(project_path, None, None);
    if let Some(earlier) = earlier
        && client.revoke(&earlier.id).await.is_err()
    {
        return Err(format!(
            "The new link is saved, but the earlier one still works. Revoke share {} on your configured server, then share again to copy the new link.",
            earlier.id
        ));
    }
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
        collections::BTreeMap,
        io::{BufRead as _, BufReader, Read as _, Write as _},
        net::{Ipv4Addr, TcpListener},
        sync::{Arc, Mutex},
    };

    use super::*;

    type Shares = Arc<Mutex<BTreeMap<String, usize>>>;

    /// A sharing server that knows its live shares by id and size.
    fn server() -> (SharingClient, Shares) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let shares = Shares::default();
        let live = shares.clone();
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
                        let id = format!("00000000-0000-0000-0000-{made:012}");
                        let key = "a".repeat(64);
                        let body = format!(
                            r#"{{"id":"{id}","partSize":8388608,"sharePath":"/s/{id}#{key}"}}"#
                        );
                        (200, body, None)
                    }
                    ("PUT", _) => {
                        live.lock().unwrap().insert(id, body.len());
                        (200, r#"{"partNumber":1,"etag":"part"}"#.into(), None)
                    }
                    ("POST", "complete") => (200, format!(r#"{{"id":"{id}","ready":true}}"#), None),
                    ("HEAD", "media") => match live.lock().unwrap().get(&id) {
                        Some(size) => (200, String::new(), Some(*size)),
                        None => (404, String::new(), None),
                    },
                    ("DELETE", _) => match live.lock().unwrap().remove(&id) {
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

    #[tokio::test]
    async fn sharing_the_same_video_again_gives_the_link_it_has() {
        let (client, shares) = server();
        let project = recording(b"video");
        let first = share(&client, project.path()).await.unwrap();
        assert_eq!(share(&client, project.path()).await.unwrap(), first);
        assert_eq!(saved(project.path()).unwrap().link, first);
        assert_eq!(shares.lock().unwrap().len(), 1);

        // A link made before the hash was saved.
        let mut meta = RecordingMeta::load_for_project(project.path()).unwrap();
        meta.sharing.as_mut().unwrap().content_hash = None;
        meta.save_for_project().unwrap();
        assert_eq!(share(&client, project.path()).await.unwrap(), first);

        // Revoked elsewhere or expired.
        shares.lock().unwrap().clear();
        let second = share(&client, project.path()).await.unwrap();
        assert_ne!(second, first);
        assert_eq!(saved(project.path()).unwrap().link, second);
        assert_eq!(shares.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_changed_video_gets_a_new_link_and_the_old_one_ends() {
        let (client, shares) = server();
        let project = recording(b"video");
        let first = share(&client, project.path()).await.unwrap();
        // As long as the first, so its size says nothing.
        std::fs::write(project.path().join("content/output.mp4"), b"other").unwrap();
        let second = share(&client, project.path()).await.unwrap();
        assert_ne!(second, first);
        let now = saved(project.path()).unwrap();
        assert_eq!(now.link, second);
        assert_eq!(shares.lock().unwrap().keys().collect::<Vec<_>>(), [&now.id]);
    }

    #[tokio::test]
    async fn a_link_of_another_server_is_left_alone() {
        let (elsewhere, theirs) = server();
        let (client, ours) = server();
        let project = recording(b"video");
        let first = share(&elsewhere, project.path()).await.unwrap();
        let second = share(&client, project.path()).await.unwrap();
        assert_ne!(second, first);
        assert_eq!(theirs.lock().unwrap().len(), 1);
        assert_eq!(ours.lock().unwrap().len(), 1);
    }
}
