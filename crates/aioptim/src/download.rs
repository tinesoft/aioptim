//! The price download, the one place aioptim uses the network: only `aioptim prices update`,
//! after the user says yes, reaches it.

use std::sync::Arc;
use std::time::Duration;

/// models.dev's table is a few megabytes.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn fetch(url: &str) -> Result<String, String> {
    agent()
        .get(url)
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(MAX_BYTES).read_to_string())
        .map_err(|e| format!("download failed: {e}"))
}

/// An HTTPS client on rustls with webpki's roots. Proxies come from the usual variables.
///
/// rustls deprecated its ring provider for lacking post-quantum key exchange; aws-lc-rs has it
/// but needs a heavier C build on every release target. The table is public, so ring's classical
/// key exchange is enough here.
#[allow(deprecated)]
fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("aioptim/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}
