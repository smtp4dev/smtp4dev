//! Shared rustls server configuration applying ServerOptions protocol/cipher restrictions.
use crate::config::ServerOptions;
use anyhow::{bail, Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::ServerConfig;
use std::sync::Arc;

fn normalize_cipher_suite_name(name: &str) -> String {
    let mut normalized = name.trim().to_ascii_uppercase().replace('-', "_");
    if let Some(rest) = normalized.strip_prefix("TLS13_") {
        normalized = format!("TLS_{rest}");
    }
    normalized
}

fn parse_protocol_versions(raw: Option<&str>) -> Result<Vec<&'static rustls::SupportedProtocolVersion>> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(rustls::ALL_VERSIONS.to_vec());
    };
    let mut versions = Vec::new();
    for token in raw.split([',', ';']).map(str::trim).filter(|t| !t.is_empty()) {
        let normalized = token.to_ascii_lowercase().replace(['_', '-', ' '], "");
        match normalized.as_str() {
            "tlsv13" | "tls13" | "tls1.3" => versions.push(&rustls::version::TLS13),
            "tlsv12" | "tls12" | "tls1.2" => versions.push(&rustls::version::TLS12),
            "tlsv11" | "tls11" | "tls1.1" | "tlsv10" | "tls10" | "tls1.0" | "ssl3" | "sslv3" => {
                // rustls does not implement TLS 1.0/1.1; ignore legacy entries if
                // at least one supported protocol remains, matching Kestrel's
                // fail-closed negotiation of unsupported protocols.
            }
            other => bail!("Unsupported TLS protocol '{token}' ({other}) in ServerOptions.SslProtocols"),
        }
    }
    if versions.is_empty() {
        bail!("ServerOptions.SslProtocols does not contain a supported TLS protocol (use TLSv1.2 and/or TLSv1.3)");
    }
    versions.dedup_by_key(|v| v.version);
    Ok(versions)
}

/// Build a rustls ServerConfig using the configured certificate, protocol
/// versions and cipher suites. Unsupported/empty lists fall back to rustls'
/// safe defaults; malformed explicit values fail startup instead of silently
/// being ignored.
pub fn build_server_config(
    opts: &ServerOptions,
    certs: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
    alpn: Vec<Vec<u8>>,
) -> Result<ServerConfig> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let base_provider = rustls::crypto::ring::default_provider();
    let suites_config = opts.tls_cipher_suites.trim();
    let provider = if suites_config.is_empty() {
        base_provider
    } else {
        let wanted: Vec<String> = suites_config
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_cipher_suite_name)
            .collect();
        if wanted.is_empty() {
            base_provider
        } else {
            let suites: Vec<_> = base_provider
                .cipher_suites
                .iter()
                .copied()
                .filter(|suite| wanted.iter().any(|name| name == &normalize_cipher_suite_name(&format!("{:?}", suite.suite()))))
                .collect();
            if suites.is_empty() {
                bail!("No supported TLS cipher suites matched ServerOptions.TlsCipherSuites");
            }
            rustls::crypto::CryptoProvider { cipher_suites: suites, ..base_provider }
        }
    };
    let versions = parse_protocol_versions(opts.ssl_protocols.as_deref())?;
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&versions)
        .context("Applying configured TLS protocol versions")?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("Building TLS server configuration")?;
    config.alpn_protocols = alpn;
    Ok(config)
}

/// Convenience helper for tests/callers that want an error message when TLS
/// options reference unsupported values.
pub fn validate_tls_options(opts: &ServerOptions) -> Result<()> {
    let _ = parse_protocol_versions(opts.ssl_protocols.as_deref())?;
    if !opts.tls_cipher_suites.trim().is_empty() {
        let provider = rustls::crypto::ring::default_provider();
        let wanted: Vec<String> = opts.tls_cipher_suites.split(',').map(normalize_cipher_suite_name).collect();
        if !provider.cipher_suites.iter().any(|suite| wanted.iter().any(|name| name == &normalize_cipher_suite_name(&format!("{:?}", suite.suite())))) {
            bail!("No supported TLS cipher suites matched ServerOptions.TlsCipherSuites");
        }
    }
    Ok(())
}
