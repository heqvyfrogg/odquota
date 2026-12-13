//! Extra TLS trust anchors for environments that inspect TLS.
//!
//! A proxy that terminates TLS re-signs every response with its own CA. That CA
//! lives in the OS certificate store, so the client must read the OS store
//! rather than a bundled root list. `rustls-tls-native-roots` does that for the
//! current user; this module adds the two cases it does not cover:
//!
//!   * Windows `LocalMachine\ROOT`, where an administrator-installed proxy CA
//!     usually lands (rustls-native-certs reads the current-user store only),
//!   * an explicit bundle named by `ODQUOTA_CA_BUNDLE` (a PEM file or a
//!     directory of them), and `SSL_CERT_FILE` for the convention tools share.
//!
//! Nothing here is trusted by default: with no bundle and no machine store
//! entry, the client behaves exactly as before.

use std::path::{Path, PathBuf};

use reqwest::Certificate;

/// Points at a PEM file, or at a directory whose `*.pem` / `*.crt` / `*.cer`
/// files are all read. The variable is a name, never a secret.
pub const CA_BUNDLE_ENV: &str = "ODQUOTA_CA_BUNDLE";
/// The OpenSSL-style convention for a single CA file. Honoured so a proxy
/// environment that already exports it works without extra configuration.
const SSL_CERT_FILE_ENV: &str = "SSL_CERT_FILE";

/// Certificates to add, plus the reasons any could not be read.
pub struct Roots {
    pub certs: Vec<Certificate>,
    /// Non-fatal problems, phrased for a human. An unreadable bundle that
    /// nobody mentions is worse than a client that reports it.
    pub warnings: Vec<String>,
}

/// Collect every additional trust anchor. A failure here never aborts the run:
/// the OS roots already loaded still validate ordinary sites, and the failure
/// itself is reported instead of silently narrowing trust.
pub fn load() -> Roots {
    let mut roots = Roots {
        certs: Vec::new(),
        warnings: Vec::new(),
    };

    let bundle = std::env::var(CA_BUNDLE_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let single_file = std::env::var(SSL_CERT_FILE_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    match bundle {
        Some(path) => add_path(&mut roots, Path::new(&path), CA_BUNDLE_ENV),
        None => {
            if let Some(path) = single_file {
                add_path(&mut roots, Path::new(&path), SSL_CERT_FILE_ENV);
            }
        }
    }

    #[cfg(windows)]
    match machine_root_der() {
        Ok(blobs) => {
            for der in blobs {
                match Certificate::from_der(&der) {
                    Ok(c) => roots.certs.push(c),
                    Err(e) => roots
                        .warnings
                        .push(format!("ローカルマシンの証明書を解析できません: {e}")),
                }
            }
        }
        Err(e) => roots
            .warnings
            .push(format!("ローカルマシンの証明書ストアを読めません: {e}")),
    }

    roots
}

/// Add every certificate from a path that is either a file or a directory.
fn add_path(roots: &mut Roots, path: &Path, origin: &str) {
    if !path.exists() {
        roots
            .warnings
            .push(format!("{origin} の参照先がありません: {}", path.display()));
        return;
    }

    if path.is_dir() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(path)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && has_cert_extension(p))
                    .collect()
            })
            .unwrap_or_default();
        // Sorted so the same directory always yields the same trust set.
        files.sort();

        if files.is_empty() {
            roots.warnings.push(format!(
                "{origin} のディレクトリに証明書ファイルがありません: {}",
                path.display()
            ));
            return;
        }

        for file in files {
            add_file(roots, &file, origin);
        }
    } else {
        add_file(roots, path, origin);
    }
}

fn has_cert_extension(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => matches!(
            ext.to_ascii_lowercase().as_str(),
            "pem" | "crt" | "cer" | "der"
        ),
        None => false,
    }
}

fn add_file(roots: &mut Roots, path: &Path, origin: &str) {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            roots.warnings.push(format!(
                "{origin} のファイルを読めません {}: {e}",
                path.display()
            ));
            return;
        }
    };

    let mut parsed = 0usize;
    for block in pem_blocks(&bytes) {
        match Certificate::from_pem(&block) {
            Ok(cert) => {
                roots.certs.push(cert);
                parsed += 1;
            }
            Err(e) => roots.warnings.push(format!(
                "{origin} の証明書を解析できません {}: {e}",
                path.display()
            )),
        }
    }

    if parsed == 0 {
        // A DER file carries exactly one certificate and no PEM markers.
        if pem_blocks(&bytes).is_empty() {
            match Certificate::from_der(&bytes) {
                Ok(cert) => roots.certs.push(cert),
                Err(e) => roots.warnings.push(format!(
                    "{origin} に PEM の証明書が見つかりません {}: {e}",
                    path.display()
                )),
            }
        }
    }
}

/// Split a byte slice into PEM certificate blocks, markers included.
fn pem_blocks(bytes: &[u8]) -> Vec<Vec<u8>> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";

    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    let mut rest = text.as_ref();
    while let Some(start) = rest.find(BEGIN) {
        let from = &rest[start..];
        let Some(end_at) = from.find(END) else {
            break;
        };
        let end = end_at + END.len();
        out.push(from.as_bytes()[..end].to_vec());
        rest = &rest[start + end..];
    }
    out
}

#[cfg(windows)]
fn machine_root_der() -> Result<Vec<Vec<u8>>, String> {
    use windows_sys::Win32::Security::Cryptography::{
        CertCloseStore, CertEnumCertificatesInStore, CertOpenStore, CERT_STORE_PROV_SYSTEM_W,
        CERT_STORE_READONLY_FLAG, CERT_SYSTEM_STORE_LOCAL_MACHINE,
    };

    // The SYSTEM provider takes the store name as a wide string when its
    // identifier is the `_W` variant.
    let store_name: Vec<u16> = "ROOT\0".encode_utf16().collect();

    // Read-only: opening a machine store for write needs administrator rights,
    // and this code only ever enumerates. Without the flag every non-elevated
    // run would report an access error instead of reading the store.
    let store = unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            0,
            0,
            CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_READONLY_FLAG,
            store_name.as_ptr() as *const core::ffi::c_void,
        )
    };
    if store.is_null() {
        return Err(format!(
            "CertOpenStore: {}",
            std::io::Error::last_os_error()
        ));
    }

    let mut out = Vec::new();
    let mut context: *mut _ = std::ptr::null_mut();
    loop {
        context = unsafe { CertEnumCertificatesInStore(store, context) };
        if context.is_null() {
            break;
        }
        let (ptr, len) = unsafe {
            let c = &*context;
            (c.pbCertEncoded, c.cbCertEncoded as usize)
        };
        if !ptr.is_null() && len > 0 {
            let der = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
            out.push(der);
        }
    }

    unsafe { CertCloseStore(store, 0) };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_blocks_extracts_each_certificate() {
        let text = "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----\n\
                    -----BEGIN CERTIFICATE-----\nBBB\n-----END CERTIFICATE-----\n";
        let blocks = pem_blocks(text.as_bytes());
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].starts_with(b"-----BEGIN CERTIFICATE-----"));
        assert!(blocks[1].ends_with(b"-----END CERTIFICATE-----"));
    }

    #[test]
    fn pem_blocks_ignores_a_truncated_block() {
        let text = "-----BEGIN CERTIFICATE-----\nAAA\n";
        assert!(pem_blocks(text.as_bytes()).is_empty());
    }

    /// The machine store is the place an administrator-installed proxy CA
    /// lands. If it cannot be opened, the feature silently loses half its value,
    /// so this asserts it opens and yields roots rather than only that the call
    /// returns without panicking.
    #[cfg(windows)]
    #[test]
    fn machine_root_store_is_readable() {
        let blobs = machine_root_der().expect("machine ROOT store must open read-only");
        assert!(
            !blobs.is_empty(),
            "machine ROOT store opened but yielded no certificates"
        );
        for der in &blobs {
            assert!(
                Certificate::from_der(der).is_ok(),
                "machine store yielded an unparsable certificate"
            );
        }
    }

    #[test]
    fn missing_bundle_is_reported_not_ignored() {
        let mut roots = Roots {
            certs: Vec::new(),
            warnings: Vec::new(),
        };
        add_path(&mut roots, Path::new("/does/not/exist.pem"), CA_BUNDLE_ENV);
        assert!(roots.certs.is_empty());
        assert_eq!(roots.warnings.len(), 1);
        assert!(roots.warnings[0].contains("ありません"));
    }
}
