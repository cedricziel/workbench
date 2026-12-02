use std::sync::Once;

/// Installs the process-wide rustls provider before the first TLS client is
/// built. reqwest 0.13 is compiled with `rustls-no-provider`, while the OIDC
/// stack still uses reqwest 0.12, which enables ring. Installing ring here lets
/// both share one provider instead of building aws-lc-rs as well.
pub(crate) fn install_provider() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}
