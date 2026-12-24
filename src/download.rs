//! Downloads for models, voices and runtimes, and the certificates every connection needs.
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::time::Duration;

/// How often a broken connection is picked up again without any progress in between.
const TRIES: u64 = 5;

/// Android keeps its certificates in files. Elsewhere the system is asked directly.
#[cfg(target_os = "android")]
fn certificates() -> &'static [reqwest::Certificate] {
    static ALL: std::sync::OnceLock<Vec<reqwest::Certificate>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        [
            "/apex/com.android.conscrypt/cacerts",
            "/system/etc/security/cacerts",
        ]
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .map(|files| {
            files
                .flatten()
                .filter_map(|file| fs::read(file.path()).ok())
                .filter_map(|pem| reqwest::Certificate::from_pem(&pem).ok())
                .collect::<Vec<_>>()
        })
        .find(|found| !found.is_empty())
        .unwrap_or_default()
    })
}

pub fn client() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    let builder = builder.tls_certs_only(certificates().iter().cloned());
    builder
}
pub fn blocking_client() -> reqwest::blocking::ClientBuilder {
    let builder = reqwest::blocking::Client::builder();
    #[cfg(target_os = "android")]
    let builder = builder.tls_certs_only(certificates().iter().cloned());
    builder
}

async fn until(cancelled: &dyn Fn() -> bool) {
    while !cancelled() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Downloads `url` into `part` and returns its SHA-256. A broken connection goes on where it
/// stopped, also when the app was closed in between, because `part` stays after a failure.
pub fn fetch(
    url: &str,
    part: &Path,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<String> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(part)
        .with_context(|| format!("creating {}", part.display()))?;
    file.try_lock()
        .context("This is being downloaded already")?;
    let mut hash = Sha256::new();
    let mut done = 0_u64;
    let mut buffer = vec![0; 1 << 20];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        done += count as u64;
    }
    drop(buffer);
    let client = client()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(30))
        .build()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut tries = 0;
            loop {
                let before = done;
                let attempt = async {
                    let mut request = client.get(url);
                    if done > 0 {
                        request = request.header("Range", format!("bytes={done}-"));
                    }
                    let mut response = request.send().await?;
                    if done > 0 && response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                        return Ok(());
                    }
                    response = response.error_for_status()?;
                    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT && done > 0 {
                        // This server only sends whole files.
                        file.set_len(0)?;
                        file.rewind()?;
                        hash = Sha256::new();
                        done = 0;
                    }
                    let total = response.content_length().map(|rest| done + rest);
                    progress(done, total);
                    while let Some(chunk) = response.chunk().await? {
                        file.write_all(&chunk)?;
                        hash.update(&chunk);
                        done += chunk.len() as u64;
                        progress(done, total);
                    }
                    Ok::<_, anyhow::Error>(())
                };
                let result = tokio::select! {
                    _ = until(cancelled) => bail!("Download cancelled"),
                    result = attempt => result,
                };
                let Err(error) = result else { break };
                let network = error.downcast_ref::<reqwest::Error>().is_some_and(|error| {
                    !error.status().is_some_and(|code| code.is_client_error())
                });
                tries = if done > before { 1 } else { tries + 1 };
                if !network || tries > TRIES {
                    return Err(error);
                }
                tracing::warn!(%error, "download interrupted, going on");
                tokio::select! {
                    _ = until(cancelled) => bail!("Download cancelled"),
                    _ = tokio::time::sleep(Duration::from_secs(tries)) => {}
                }
            }
            Ok(())
        })?;
    file.sync_all()?;
    Ok(crate::assets::hex(&hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves `body`, but the first answer ends after `cut` bytes.
    fn unreliable_server(body: &'static [u8], cut: usize) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (index, stream) in listener.incoming().take(2).enumerate() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let count = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..count]).to_lowercase();
                let start = request
                    .split_once("range: bytes=")
                    .and_then(|(_, rest)| rest.split('-').next()?.parse::<usize>().ok());
                assert_eq!(start, (index > 0).then_some(cut));
                let start = start.unwrap_or(0);
                let end = if index == 0 { cut } else { body.len() };
                let status = if index == 0 {
                    "200 OK"
                } else {
                    "206 Partial Content"
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len() - start
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(&body[start..end]).unwrap();
            }
        });
        address
    }

    #[test]
    fn a_broken_connection_goes_on_where_it_stopped() {
        let body = b"a model that takes a while to arrive";
        let folder = tempfile::tempdir().unwrap();
        let part = folder.path().join("model.part");
        let mut last = (0, None);
        let hash = fetch(
            &unreliable_server(body, 9),
            &part,
            &|| false,
            &mut |done, total| {
                last = (done, total);
            },
        )
        .unwrap();
        assert_eq!(fs::read(&part).unwrap(), body);
        assert_eq!(last, (body.len() as u64, Some(body.len() as u64)));
        assert_eq!(hash, crate::assets::hex(&Sha256::digest(body)));
    }
}
