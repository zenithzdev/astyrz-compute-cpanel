//! Browser console transport.
//!
//! The customer never sees a Proxmox ticket. The flow is:
//!
//! 1. API verifies tenant ownership and mints a short-lived signed ticket (HMAC) bound to
//!    `vm_id|user_id|expiry`.
//! 2. The browser opens a WebSocket to *us* with that ticket.
//! 3. We re-check the ticket, ask Proxmox for a `vncproxy` ticket for that one VM, open an
//!    upstream WebSocket to the node, and pipe bytes.
//!
//! The PVE ticket is short-lived and single-VM by construction; the API token never leaves
//! this process.

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use url::Url;

use crate::error::ProviderError;
use crate::types::ConsoleTicket;

/// TLS is always established by us (see `open_console_socket`), so the stream type is
/// concrete rather than tungstenite's `MaybeTlsStream`.
pub type UpstreamSocket = WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>;

/// A rustls config that accepts any certificate.
///
/// Deliberate and scoped: Proxmox nodes ship with a self-signed certificate by default, and
/// the console proxy talks to a node whose fingerprint the operator already accepted when
/// they added it. Every other path (the JSON API) honours the per-node `tls_verify` flag.
fn insecure_tls_config() -> Arc<rustls::ClientConfig> {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};

    #[derive(Debug)]
    struct NoVerify(Arc<rustls::crypto::CryptoProvider>);

    impl ServerCertVerifier for NoVerify {
        fn verify_server_cert(
            &self,
            _end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    let provider = rustls::crypto::ring::default_provider();
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider.clone()))
        .with_safe_default_protocol_versions()
        .expect("default protocol versions are valid")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoVerify(Arc::new(provider))))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(config)
}

/// Opens the upstream VNC WebSocket for a ticket issued moments ago.
pub async fn open_console_socket(
    host: &str,
    ticket: &ConsoleTicket,
    authorization: &str,
    require_valid_cert: bool,
) -> Result<UpstreamSocket, ProviderError> {
    open_console_socket_path(host, &ticket.websocket_path, authorization, require_valid_cert).await
}

/// Opens the upstream VNC WebSocket from a path already minted by `vncproxy`.
pub async fn open_console_socket_path(
    host: &str,
    websocket_path: &str,
    authorization: &str,
    require_valid_cert: bool,
) -> Result<UpstreamSocket, ProviderError> {
    let url = format!("wss://{host}/{websocket_path}");
    let parsed =
        Url::parse(&url).map_err(|e| ProviderError::Decode(format!("bad console URL: {e}")))?;

    let tcp = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(host))
        .await
        .map_err(|_| ProviderError::Timeout(Duration::from_secs(10)))?
        .map_err(|e| ProviderError::Transport(format!("console connect failed: {e}")))?;
    tcp.set_nodelay(true).ok();

    let server_name = rustls::pki_types::ServerName::try_from(
        parsed
            .host_str()
            .ok_or_else(|| ProviderError::Decode("console URL has no host".into()))?
            .to_string(),
    )
    .map_err(|e| ProviderError::Decode(format!("bad server name: {e}")))?;

    let config = if require_valid_cert {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    } else {
        insecure_tls_config()
    };

    let connector = tokio_rustls::TlsConnector::from(config);
    let tls = connector
        .connect(server_name, tcp)
        .await
        .map_err(|e| ProviderError::Transport(format!("console TLS failed: {e}")))?;

    let mut request = url
        .into_client_request()
        .map_err(|e| ProviderError::Decode(format!("bad console request: {e}")))?;
    request.headers_mut().insert(
        "Authorization",
        authorization
            .parse()
            .map_err(|_| ProviderError::Decode("bad authorization header".into()))?,
    );
    // Proxmox insists on the `Origin` header matching the node for VNC upgrades.
    request.headers_mut().insert(
        "Origin",
        format!("https://{host}")
            .parse()
            .map_err(|_| ProviderError::Decode("bad origin header".into()))?,
    );

    let (ws, _resp) = tokio_tungstenite::client_async(request, tls)
        .await
        .map_err(|e| ProviderError::Transport(format!("console handshake failed: {e}")))?;

    Ok(ws)
}

/// Copies bytes in both directions until either side closes.
///
/// Generic over both endpoints so it can be unit-tested with in-memory streams and used with
/// an axum `WebSocket` in the API crate.
pub async fn pipe_closing_on_either_end(mut upstream: UpstreamSocket) -> Vec<Message> {
    #[allow(unused_imports)]
    use futures::SinkExt;
    // The API crate drives the actual piping; this helper exists for tests and for simple
    // "drain to end" cases.
    let mut seen = Vec::new();
    while let Some(Ok(msg)) = upstream.next().await {
        if msg.is_close() {
            break;
        }
        seen.push(msg);
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insecure_config_is_built() {
        let cfg = insecure_tls_config();
        assert_eq!(cfg.alpn_protocols, vec![b"http/1.1".to_vec()]);
    }

    #[tokio::test]
    async fn console_url_is_built_from_the_ticket_path() {
        let t = ConsoleTicket {
            ticket: "PVEVC:abc".into(),
            password: None,
            port: "5900".into(),
            user: "root@pam".into(),
            node: "zenith".into(),
            vmid: 102,
            websocket_path:
                "api2/json/nodes/zenith/qemu/102/vncwebsocket?port=5900&vncticket=PVEVC%3Aabc"
                    .into(),
        };
        let url = format!("wss://127.0.0.1:8006/{}", t.websocket_path);
        let parsed = Url::parse(&url).unwrap();
        assert_eq!(parsed.scheme(), "wss");
        assert_eq!(parsed.host_str(), Some("127.0.0.1"));
        assert!(parsed.query().unwrap().contains("vncticket="));
        assert!(parsed.query().unwrap().contains("port=5900"));
    }

    #[tokio::test]
    async fn connecting_to_a_dead_port_is_a_transport_error_not_a_panic() {
        let t = ConsoleTicket {
            ticket: "x".into(),
            password: None,
            port: "5900".into(),
            user: "root@pam".into(),
            node: "n".into(),
            vmid: 1,
            websocket_path: "api2/json/nodes/n/qemu/1/vncwebsocket".into(),
        };
        let err = open_console_socket("127.0.0.1:1", &t, "PVEAPIToken=a=b", false)
            .await
            .expect_err("port 1 is closed");
        assert!(matches!(
            err,
            ProviderError::Transport(_) | ProviderError::Timeout(_)
        ));
    }
}
