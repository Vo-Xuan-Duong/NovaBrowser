use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use obscura_net::client::ResourceRequest;
use obscura_net::ObscuraHttpClient;
use url::Url;

const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;

pub async fn save(url: &Url, directory: &Path) -> Result<String, String> {
    let client = ObscuraHttpClient::new();
    let request = ResourceRequest::navigation().with_max_response_bytes(MAX_DOWNLOAD_BYTES);
    let response = tokio::time::timeout(Duration::from_secs(45),
        client.fetch_resource_with_callbacks(url, request, None))
        .await.map_err(|_| "Download timed out".to_owned())?
        .map_err(|error| error.to_string())?;
    if !(200..300).contains(&response.status) {
        return Err(format!("Download failed (HTTP {})", response.status));
    }
    let leaf = response.url.path_segments().and_then(|mut parts| parts.next_back()).unwrap_or("");
    let file = leaf.chars().take(100).map(|ch| {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') { ch } else { '_' }
    }).collect::<String>();
    // A fixed prefix also excludes reserved Windows device names such as CON.
    let file = format!("nova-{}", if file.trim_matches('.').is_empty() { "download" } else { file.trim_end_matches('.') });
    let directory = directory.to_path_buf();
    tokio::task::spawn_blocking(move || write_unique(directory, &file, &response.body))
        .await.map_err(|error| error.to_string())?
}

fn write_unique(directory: PathBuf, name: &str, bytes: &[u8]) -> Result<String, String> {
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    for attempt in 0..100 {
        let name = if attempt == 0 { name.to_owned() } else { format!("{attempt}-{name}") };
        let path = directory.join(name);
        let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        };
        if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(error.to_string());
        }
        return Ok(path.to_string_lossy().into_owned());
    }
    Err("No unused download filename is available".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn saving_same_name_keeps_both_files() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let folder = std::env::temp_dir().join(format!("nova-download-{}-{stamp}", std::process::id()));
        let first = write_unique(folder.clone(), "nova-file.txt", b"first").unwrap();
        let second = write_unique(folder.clone(), "nova-file.txt", b"second").unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), b"first");
        assert_eq!(std::fs::read(&second).unwrap(), b"second");
        std::fs::remove_file(first).unwrap();
        std::fs::remove_file(second).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }
}
