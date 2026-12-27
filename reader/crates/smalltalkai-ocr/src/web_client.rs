//! The web client of the speech and OCR workers, for models that run on a server.
use anyhow::Result;
use reqwest::blocking::{Client, ClientBuilder};
use std::time::Duration;

/// A local model never connects. Its client loads no certificates, as that takes time and fails on
/// a small Linux system that has none.
pub fn new(provider: &str, connect: Duration) -> Result<Client> {
    let builder = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect);
    let builder = if provider.starts_with("local_") {
        builder.tls_certs_only([])
    } else {
        system_roots(builder)
    };
    Ok(builder.build()?)
}

/// Trusts the phone's own certificates. The default verifier asks Android through
/// Java, which this process does not have.
fn system_roots(builder: ClientBuilder) -> ClientBuilder {
    #[cfg(target_os = "android")]
    {
        let folders = [
            "/apex/com.android.conscrypt/cacerts",
            "/system/etc/security/cacerts",
        ];
        let certificates: Vec<_> = folders
            .iter()
            .filter_map(|folder| std::fs::read_dir(folder).ok())
            .map(|files| {
                files
                    .flatten()
                    .filter_map(|file| std::fs::read(file.path()).ok())
                    .filter_map(|pem| reqwest::Certificate::from_pem(&pem).ok())
                    .collect::<Vec<_>>()
            })
            .find(|certificates| !certificates.is_empty())
            .unwrap_or_default();
        builder.tls_certs_only(certificates)
    }
    #[cfg(not(target_os = "android"))]
    builder
}
