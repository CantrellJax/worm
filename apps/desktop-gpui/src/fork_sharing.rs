use std::{path::PathBuf, sync::atomic::AtomicBool};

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
    let client = cap_cloud_sharing::SharingClient::configured()?;
    let mut meta = RecordingMeta::load_for_project(&project_path)
        .map_err(|_| "Could not read this recording.")?;
    let item = client
        .upload_file(
            &meta.output_path(),
            &meta.pretty_name,
            "video/mp4",
            progress,
            &cancel,
        )
        .await?;
    meta.sharing = Some(SharingMeta {
        id: item.id.clone(),
        link: item.link.clone(),
        content_hash: None,
    });
    meta.upload = None;
    if meta.save_for_project().is_err() {
        return Err(match client.revoke(&item.id).await {
            Ok(()) => "The link could not be saved locally, so the new share was revoked. Your source recording is safe.".into(),
            Err(_) => format!("The link could not be saved locally. Revoke share {} on your configured server; your source recording is safe.", item.id),
        });
    }
    crate::automation::upload_completed(&project_path, None, None);
    Ok(UploadResult::Success(item.link))
}

pub async fn share_rendered_screenshot(
    image_bytes: Vec<u8>,
    content_type: &str,
    name: Option<String>,
) -> Result<ScreenshotShareOutcome, String> {
    if !enabled() {
        return Ok(ScreenshotShareOutcome::NotAuthenticated);
    }
    let client = cap_cloud_sharing::SharingClient::configured()?;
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
    let revoked = match cap_cloud_sharing::SharingClient::configured() {
        Ok(client) => client.revoke(&id).await,
        Err(error) => Err(error),
    };
    if let Err(error) = revoked {
        tracing::warn!(%error, "revoking a replaced screenshot share failed");
    }
}
