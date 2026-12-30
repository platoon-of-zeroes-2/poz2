//! The HTTPS client for the outside services the site asks: Steam, Relic and GitHub.

use std::sync::Arc;
use std::time::Duration;

/// Whether this CPU has what graviola, the TLS crypto, needs; it panics otherwise.
pub fn tls_cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("aes")
            && std::arch::is_x86_feature_detected!("ssse3")
            && std::arch::is_x86_feature_detected!("avx")
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("adx")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("pclmulqdq")
    }
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("aes")
            && std::arch::is_aarch64_feature_detected!("sha2")
            && std::arch::is_aarch64_feature_detected!("pmull")
            && std::arch::is_aarch64_feature_detected!("neon")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

/// A client that speaks HTTPS only, follows no redirect and gives up after `timeout`.
pub fn agent(timeout: Duration) -> Result<ureq::Agent, String> {
    if !tls_cpu_supported() {
        return Err("this CPU lacks the AES/AVX2 features HTTPS needs".into());
    }
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(rustls_graviola::default_provider()))
        .build();
    Ok(ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .user_agent(format!("poz2-web/{}", poz2_version::wire_version()))
        .build()
        .new_agent())
}

/// The answer's body, refused when it is over `most` bytes.
pub fn body(mut res: ureq::http::Response<ureq::Body>, most: u64) -> Result<Vec<u8>, String> {
    res.body_mut().with_config().limit(most).read_to_vec().map_err(|e| e.to_string())
}
