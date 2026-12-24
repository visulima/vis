//! The TLS root strategy.
//!
//! By default a request trusts the bundled Mozilla roots only, and the OS trust store is never read, so a run
//! that does not need a custom root pays nothing for one. When `NODE_EXTRA_CA_CERTS` or `SSL_CERT_FILE` names a
//! PEM file, the roots become the OS trust store plus that file, which is how Node treats
//! `NODE_EXTRA_CA_CERTS`: the file adds to the default store. `ureq`'s own API only replaces the bundled roots
//! with the list it is given, so the combined list is built here.
//!
//! `SSL_CERT_FILE` and `SSL_CERT_DIR` follow the OpenSSL convention that `rustls-native-certs` implements: when either
//! is set, it names the trust store itself and stands in for the platform's (a Linux bundle such as
//! `/etc/ssl/certs/ca-certificates.crt`), and the file is added to that. Setting only `NODE_EXTRA_CA_CERTS` adds the
//! file to the platform's store.
//!
//! The OS store is read through `rustls-native-certs`, except on macOS: that crate links the Security and
//! CoreFoundation frameworks, and the dynamic loader would then load them on every start (about +11 M
//! instructions, +50%, for `vis --version`). There the `security` tool prints the keychains' certificates
//! instead, which costs a process only on this path.

use std::fs;
use std::path::{Path, PathBuf};

use ureq::tls::{parse_pem, Certificate, PemItem, RootCerts, TlsConfig};

/// The PEM files named by `NODE_EXTRA_CA_CERTS` and `SSL_CERT_FILE` (each when set and not empty).
pub(super) fn extra_ca_files(lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Vec<PathBuf> {
    ["NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE"]
        .iter()
        .filter_map(|name| lookup(name))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The TLS settings for a client whose extra CA files are `extra`.
pub(super) fn tls_config(extra: &[PathBuf]) -> TlsConfig {
    if extra.is_empty() {
        return TlsConfig::default();
    }

    let mut certs = os_roots();

    // Node warns about a file it cannot read and carries on with the default store, so an unreadable file or a
    // malformed block adds nothing here either.
    for file in extra {
        if let Ok(pem) = fs::read(file) {
            certs.extend(certificates(&pem));
        }
    }

    TlsConfig::builder().root_certs(RootCerts::new_with_certs(&certs)).build()
}

/// The TLS settings for a client that trusts the certificates of `files` and nothing else, neither the bundled roots nor
/// the OS store: a server it accepts is one Node, which adds the same files to its own roots, accepts too.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn tls_config_only(files: &[PathBuf]) -> TlsConfig {
    let certs: Vec<Certificate<'static>> =
        files.iter().filter_map(|file| fs::read(file).ok()).flat_map(|pem| certificates(&pem)).collect();

    TlsConfig::builder().root_certs(RootCerts::new_with_certs(&certs)).build()
}

/// Whether `file` is readable and holds at least one certificate and nothing but certificates, each a root OpenSSL would
/// take as one (see [`super::x509::is_plain_root`]): the client trusts every certificate of the file as an anchor and checks
/// nothing about it, so a file Node would refuse or warn about (an expired root, an intermediate, a certificate that may not
/// sign) is left to Node.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn holds_only_certificates(file: &Path) -> bool {
    let Ok(pem) = fs::read(file) else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX));
    let mut found = false;

    for item in parse_pem(&pem) {
        match item {
            Ok(PemItem::Certificate(certificate)) if super::x509::is_plain_root(certificate.der(), now) => found = true,
            _ => return false,
        }
    }

    found
}

#[cfg(not(target_os = "macos"))]
fn os_roots() -> Vec<Certificate<'static>> {
    // Errors are dropped: a store that is partly unreadable still adds what could be read.
    rustls_native_certs::load_native_certs()
        .certs
        .iter()
        .map(|der| Certificate::from_der(der.as_ref()).to_owned())
        .collect()
}

/// The certificates in the system root, system and login keychains. Unlike the trust evaluation behind
/// `rustls-native-certs`, this does not apply per-certificate trust settings, so a certificate a user marked as
/// "never trust" is still accepted when it is in a keychain.
#[cfg(target_os = "macos")]
fn os_roots() -> Vec<Certificate<'static>> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let keychains = [
        Some(PathBuf::from("/System/Library/Keychains/SystemRootCertificates.keychain")),
        Some(PathBuf::from("/Library/Keychains/System.keychain")),
        home.map(|home| home.join("Library/Keychains/login.keychain-db")),
    ];
    let Ok(output) = std::process::Command::new("/usr/bin/security")
        .args(["find-certificate", "-a", "-p"])
        .args(keychains.iter().flatten().filter(|keychain| keychain.exists()))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };

    certificates(&output.stdout)
}

/// The certificate blocks of a PEM file; anything else in it is skipped.
fn certificates(pem: &[u8]) -> Vec<Certificate<'static>> {
    parse_pem(pem)
        .filter_map(Result::ok)
        .filter_map(|item| match item {
            PemItem::Certificate(cert) => Some(cert.to_owned()),
            _ => None,
        })
        .collect()
}
