// SPDX-License-Identifier: GPL-3.0-only
//! Trust-on-first-use certificate pinning (Tls.kt): normal certificate checks against the phone's
//! trusted certificates, or only the one certificate the user confirmed by its SHA-256 fingerprint.
//! Never "trust all".

use std::sync::{Arc, Mutex, OnceLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use sha2::Digest;

/// The error text a pin mismatch is reported with, so it can be told apart from other certificate errors.
pub const PIN_MISMATCH: &str = "adctrl-pinned-certificate-changed";
const CAPTURED: &str = "adctrl-certificate-captured";

#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    static P: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    P.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider())).clone()
}

/// The phone's trusted certificates (/etc/ssl/certs), or the Mozilla set when those can't be read.
fn roots() -> Arc<RootCertStore> {
    static R: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    R.get_or_init(|| {
        let mut store = RootCertStore::empty();
        let native = rustls_native_certs::load_native_certs();
        for c in native.certs {
            let _ = store.add(c);
        }
        if store.is_empty() {
            store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        Arc::new(store)
    })
    .clone()
}

/// SHA-256 of the DER certificate, as colon-separated upper-case hex.
pub fn fingerprint(der: &[u8]) -> String {
    sha2::Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

#[derive(Debug)]
struct PinVerifier {
    pin: Option<String>,
    inner: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(&self, end_entity: &CertificateDer<'_>, intermediates: &[CertificateDer<'_>], server_name: &ServerName<'_>, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, Error> {
        match &self.pin {
            None => self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp, now),
            Some(pin) => {
                // The pinned certificate is accepted as it is (a self-signed one often names something else).
                if fingerprint(end_entity).eq_ignore_ascii_case(pin) {
                    return Ok(ServerCertVerified::assertion());
                }
                self.inner
                    .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
                    .map_err(|_| Error::General(PIN_MISMATCH.into()))
            }
        }
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider().signature_verification_algorithms.supported_schemes()
    }
}

/// TLS settings for one server: normal checks, or only [pin] (plus what the phone trusts anyway).
pub fn config(pin: Option<&str>) -> rustls::ClientConfig {
    let inner = WebPkiServerVerifier::builder_with_provider(roots(), provider()).build().expect("trusted certificates");
    let v = PinVerifier { pin: pin.filter(|p| !p.is_empty()).map(str::to_string), inner };
    let mut c = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(v))
        .with_no_client_auth();
    c.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    c
}

#[derive(Debug)]
struct Capture(Arc<Mutex<Option<Vec<u8>>>>);

impl ServerCertVerifier for Capture {
    fn verify_server_cert(&self, end_entity: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
        *self.0.lock().unwrap() = Some(end_entity.to_vec());
        Err(Error::General(CAPTURED.into()))
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General(CAPTURED.into()))
    }
    fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General(CAPTURED.into()))
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider().signature_verification_algorithms.supported_schemes()
    }
}

/// What the user is asked to trust: the server's certificate as fetched (nothing was sent to it).
#[derive(Clone, Debug)]
pub struct CertInfo {
    pub host: String,
    pub subject: String,
    pub fingerprint: String,
}

/// Reads the certificate [host]:[port] presents without trusting it: the handshake stops as soon as
/// the certificate arrives, so no request (and no password) is ever sent.
pub async fn fetch_leaf(host: &str, port: u16) -> Option<CertInfo> {
    let slot = Arc::new(Mutex::new(None));
    let mut c = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .ok()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Capture(slot.clone())))
        .with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    let http = reqwest::Client::builder()
        .referer(false)
        .use_preconfigured_tls(c)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .ok()?;
    let h = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    let _ = http.get(format!("https://{h}:{port}/")).send().await;
    let der = slot.lock().unwrap().take()?;
    Some(CertInfo { host: host.to_string(), subject: subject_of(&der).unwrap_or_default(), fingerprint: fingerprint(&der) })
}

// ---------- A small DER reader, just enough for the certificate's subject ----------

fn tlv(d: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *d.first()?;
    let first = *d.get(1)? as usize;
    let (len, hdr) = if first < 0x80 {
        (first, 2)
    } else {
        let n = first & 0x7f;
        if n == 0 || n > 4 {
            return None;
        }
        let mut l = 0usize;
        for i in 0..n {
            l = (l << 8) | *d.get(2 + i)? as usize;
        }
        (l, 2 + n)
    };
    let body = d.get(hdr..hdr + len)?;
    Some((tag, body, &d[hdr + len..]))
}

/// "CN=adguard.lan, O=Home" from the certificate's subject.
fn subject_of(der: &[u8]) -> Option<String> {
    let (_, cert, _) = tlv(der)?;
    let (_, tbs, _) = tlv(cert)?;
    let mut rest = tbs;
    let mut fields = vec![];
    while !rest.is_empty() {
        let (tag, body, r) = tlv(rest)?;
        fields.push((tag, body));
        rest = r;
    }
    // [0] version (optional), serial, signature, issuer, validity, subject
    let start = if fields.first()?.0 == 0xa0 { 1 } else { 0 };
    let subject = fields.get(start + 4)?.1;
    let mut parts = vec![];
    let mut rest = subject;
    while !rest.is_empty() {
        let (_, set, r) = tlv(rest)?;
        rest = r;
        let (_, atv, _) = tlv(set)?;
        let (_, oid, after) = tlv(atv)?;
        let (_, value, _) = tlv(after)?;
        let name = match oid {
            [0x55, 0x04, 0x03] => "CN",
            [0x55, 0x04, 0x0a] => "O",
            [0x55, 0x04, 0x0b] => "OU",
            [0x55, 0x04, 0x06] => "C",
            [0x55, 0x04, 0x07] => "L",
            [0x55, 0x04, 0x08] => "ST",
            _ => continue,
        };
        parts.push(format!("{name}={}", String::from_utf8_lossy(value)));
    }
    Some(parts.join(", "))
}
