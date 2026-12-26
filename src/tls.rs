//! Ephemeral self-signed HTTPS for LAN shares.
//!
//! Every share gets a fresh certificate generated in memory (never written to
//! the shared folder) covering the advertised IPv4 addresses plus localhost.
//! The SHA-256 of the DER certificate is shown locally so the person sharing
//! can compare it against the browser warning. No plaintext fallback exists.

use std::future::Future;
use std::io;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::Router;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

/// Maximum connections being handshaken or served at once. Bounds memory and
/// CPU use from a flood of half-open TLS handshakes.
const MAX_CONNECTIONS: usize = 64;
/// A TCP peer that does not finish the TLS handshake is dropped.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Grace period for in-flight requests after shutdown starts.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(1500);

/// An in-memory certificate/key pair and the acceptor that uses it.
pub struct TlsIdentity {
    /// DER-encoded leaf certificate, used by trusted tests to pin the host.
    pub cert_der: Vec<u8>,
    /// Lowercase hex SHA-256 of `cert_der`.
    pub fingerprint: String,
    pub acceptor: TlsAcceptor,
}

/// Generate a fresh self-signed certificate for one share session.
///
/// The certificate covers `advertised` IPv4 SANs, `127.0.0.1` (and `::1`) and
/// the DNS name `localhost`.
pub fn generate(advertised: &[Ipv4Addr]) -> anyhow::Result<TlsIdentity> {
    let mut names: Vec<String> = vec![
        "localhost".to_string(),
        Ipv4Addr::LOCALHOST.to_string(),
        "::1".to_string(),
    ];
    for ip in advertised {
        let s = ip.to_string();
        if !names.contains(&s) {
            names.push(s);
        }
    }

    let mut params = rcgen::CertificateParams::new(names).context("invalid certificate names")?;
    // Keep the validity period bounded and comfortably around current clocks.
    params.not_before = rcgen::date_time_ymd(2020, 1, 1);
    params.not_after = rcgen::date_time_ymd(2050, 1, 1);
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "lanslice");

    let key = rcgen::KeyPair::generate().context("could not generate TLS key")?;
    let cert = params
        .self_signed(&key)
        .context("could not sign TLS certificate")?;
    let cert_der = cert.der().to_vec();
    let fingerprint = fingerprint_hex(&cert_der);

    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let config = server_config(cert_der.clone(), key_der)?;

    Ok(TlsIdentity {
        cert_der,
        fingerprint,
        acceptor: TlsAcceptor::from(Arc::new(config)),
    })
}

#[allow(deprecated)] // ring provider is the pinned crypto backend for this crate
fn server_config(
    cert_der: Vec<u8>,
    key_der: PrivateKeyDer<'static>,
) -> anyhow::Result<ServerConfig> {
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("could not configure TLS")?
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(cert_der)], key_der)
        .context("could not configure TLS")?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// Lowercase hex SHA-256 of a DER certificate.
pub fn fingerprint_hex(cert_der: &[u8]) -> String {
    let digest = Sha256::digest(cert_der);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Serve `app` over TLS on `listener` until `shutdown` completes.
///
/// Connections (including TLS handshakes) are bounded by `MAX_CONNECTIONS`,
/// established connections are allowed a short graceful shutdown, and plaintext
/// or failed handshakes are simply dropped without affecting other clients.
pub async fn serve(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    app: Router,
    shutdown: impl Future<Output = ()> + Send,
) -> io::Result<()> {
    let service = app.into_service::<Incoming>();
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut tasks: JoinSet<()> = JoinSet::new();

    tokio::pin!(shutdown);

    loop {
        while tasks.try_join_next().is_some() {}

        let permit = tokio::select! {
            _ = &mut shutdown => break,
            permit = permits.clone().acquire_owned() => match permit {
                Ok(p) => p,
                Err(_) => break,
            },
        };

        let accepted = tokio::select! {
            _ = &mut shutdown => {
                drop(permit);
                break;
            }
            res = listener.accept() => res,
        };

        match accepted {
            Ok((stream, _peer)) => {
                let acceptor = acceptor.clone();
                let service = service.clone();
                let mut conn_shutdown = shutdown_rx.clone();
                tasks.spawn(async move {
                    let _permit = permit;
                    let _ = stream.set_nodelay(true);
                    let tls = match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream))
                        .await
                    {
                        Ok(Ok(stream)) => stream,
                        _ => return,
                    };
                    let io = TokioIo::new(tls);
                    let svc = TowerToHyperService::new(service);
                    let conn = http1::Builder::new()
                        .timer(hyper_util::rt::TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(10))
                        .serve_connection(io, svc);
                    tokio::pin!(conn);
                    tokio::select! {
                        _ = conn.as_mut() => {}
                        _ = conn_shutdown.changed() => {
                            if *conn_shutdown.borrow() {
                                conn.as_mut().graceful_shutdown();
                                let _ = tokio::time::timeout(
                                    SHUTDOWN_GRACE,
                                    conn.as_mut(),
                                )
                                .await;
                            }
                        }
                    }
                });
            }
            Err(e) => {
                drop(permit);
                if e.kind() == io::ErrorKind::ConnectionAborted {
                    continue;
                }
                // Transient accept errors (e.g. fd exhaustion) should not kill
                // the share; back off briefly and keep trying.
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }

    drop(listener);
    let _ = shutdown_tx.send(true);

    let drain = async { while tasks.join_next().await.is_some() {} };
    let _ = tokio::time::timeout(SHUTDOWN_GRACE + Duration::from_millis(250), drain).await;
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_has_hex_fingerprint_keyed_to_cert() {
        let id = generate(&["192.168.1.23".parse().unwrap()]).unwrap();
        assert!(!id.cert_der.is_empty());
        assert_eq!(id.fingerprint.len(), 64);
        assert!(id
            .fingerprint
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(id.fingerprint, fingerprint_hex(&id.cert_der));

        let other = generate(&["192.168.1.23".parse().unwrap()]).unwrap();
        assert_ne!(id.cert_der, other.cert_der);
        assert_ne!(id.fingerprint, other.fingerprint);
    }
}
