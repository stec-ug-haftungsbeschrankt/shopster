//! TLS for the pooled (`tokio-postgres`) connections.
//!
//! Whenever TLS is negotiated, the server certificate and host name are verified. Trust
//! anchors are the operating system's store plus an optional `sslrootcert=<pem file>` from
//! the connection string, or whatever `DatabaseSelector::with_tls_config` supplies.

use std::sync::Arc;

use diesel::{ConnectionError, ConnectionResult};
use diesel_async::AsyncPgConnection;
use diesel_async::pooled_connection::{AsyncDieselConnectionManager, ManagerConfig};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use rustls::{ClientConfig, RootCertStore};
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::error::ShopsterError;

/// The parts of a libpq connection string that `tokio-postgres` does not understand,
/// separated from the rest.
#[derive(Debug, PartialEq, Eq)]
struct PoolConnectionString {
    connection_string: String,
    root_cert_path: Option<String>,
}

/// Rewrites one `key=value` parameter. `None` removes it from the connection string.
fn rewrite_parameter(
    parameter: &str,
    root_cert_path: &mut Option<String>,
    url_encoded: bool,
) -> Option<String> {
    let Some((key, value)) = parameter.split_once('=') else {
        return Some(parameter.to_string());
    };
    match key {
        "sslrootcert" => {
            let value = if url_encoded {
                percent_decode(value)
            } else {
                value.trim_matches('\'').to_string()
            };
            // `system` is libpq's name for the OS trust store, which is always used.
            if value != "system" {
                *root_cert_path = Some(value);
            }
            None
        }
        // Verification is always on, so both map to "TLS is mandatory".
        "sslmode" => Some(match value.trim_matches('\'') {
            "verify-ca" | "verify-full" => "sslmode=require".to_string(),
            "allow" => "sslmode=prefer".to_string(),
            _ => parameter.to_string(),
        }),
        _ => Some(parameter.to_string()),
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| value.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                i += 3;
            }
            None => {
                decoded.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn prepare(connection_string: &str) -> PoolConnectionString {
    let mut root_cert_path = None;

    let connection_string = if connection_string.contains("://") {
        match connection_string.split_once('?') {
            Some((main, query)) => {
                let query: Vec<String> = query
                    .split('&')
                    .filter_map(|p| rewrite_parameter(p, &mut root_cert_path, true))
                    .collect();
                if query.is_empty() {
                    main.to_string()
                } else {
                    format!("{}?{}", main, query.join("&"))
                }
            }
            None => connection_string.to_string(),
        }
    } else {
        connection_string
            .split(' ')
            .filter_map(|p| rewrite_parameter(p, &mut root_cert_path, false))
            .collect::<Vec<_>>()
            .join(" ")
    };

    PoolConnectionString {
        connection_string,
        root_cert_path,
    }
}

fn default_client_config(root_cert_path: Option<&str>) -> Result<ClientConfig, ShopsterError> {
    let error = |message: String| ShopsterError::DatabaseConnectionError(message);

    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);

    if let Some(path) = root_cert_path {
        let certificates = CertificateDer::pem_file_iter(path)
            .and_then(|iter| iter.collect::<Result<Vec<_>, _>>())
            .map_err(|e| error(format!("Cannot read sslrootcert: {e}")))?;
        if certificates.is_empty() {
            return Err(error("sslrootcert contains no certificate".to_string()));
        }
        for certificate in certificates {
            roots
                .add(certificate)
                .map_err(|e| error(format!("Invalid sslrootcert: {e}")))?;
        }
    }

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| error(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

async fn establish(
    connection_string: String,
    tls: ClientConfig,
) -> ConnectionResult<AsyncPgConnection> {
    let config: tokio_postgres::Config = connection_string
        .parse()
        .map_err(|e: tokio_postgres::Error| ConnectionError::InvalidConnectionUrl(e.to_string()))?;
    let (client, connection) = config
        .connect(MakeRustlsConnect::new(tls))
        .await
        .map_err(|e| {
            ConnectionError::BadConnection(format!("{e}: {:?}", std::error::Error::source(&e)))
        })?;
    AsyncPgConnection::try_from_client_and_connection(client, connection).await
}

/// Builds the pool connection manager for `connection_string`.
pub(crate) fn connection_manager(
    connection_string: &str,
    tls: Option<&ClientConfig>,
) -> Result<AsyncDieselConnectionManager<AsyncPgConnection>, ShopsterError> {
    let prepared = prepare(connection_string);
    let tls = match tls {
        Some(tls) => tls.clone(),
        None => default_client_config(prepared.root_cert_path.as_deref())?,
    };

    let mut config = ManagerConfig::default();
    config.custom_setup = Box::new(move |url| Box::pin(establish(url.to_string(), tls.clone())));
    Ok(AsyncDieselConnectionManager::new_with_config(
        prepared.connection_string,
        config,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_ordinary_connection_strings_untouched() {
        for input in [
            "postgres://u:p@h:5432/shop",
            "postgres://u:p@h/shop?sslmode=require&connect_timeout=5",
            "host=db user=u password='a  b' dbname=shop",
        ] {
            assert_eq!(
                prepare(input),
                PoolConnectionString {
                    connection_string: input.to_string(),
                    root_cert_path: None
                }
            );
        }
    }

    #[test]
    fn maps_verifying_ssl_modes_and_extracts_the_root_certificate() {
        let prepared =
            prepare("postgres://h/shop?sslmode=verify-full&sslrootcert=%2Fetc%2Fca%20x.pem");
        assert_eq!(
            prepared.connection_string,
            "postgres://h/shop?sslmode=require"
        );
        assert_eq!(prepared.root_cert_path.as_deref(), Some("/etc/ca x.pem"));

        let prepared = prepare("host=db sslmode=verify-ca sslrootcert=/ca.pem");
        assert_eq!(prepared.connection_string, "host=db sslmode=require");
        assert_eq!(prepared.root_cert_path.as_deref(), Some("/ca.pem"));
    }

    #[test]
    fn system_root_store_needs_no_file() {
        let prepared = prepare("postgres://h/shop?sslrootcert=system");
        assert_eq!(prepared.connection_string, "postgres://h/shop");
        assert_eq!(prepared.root_cert_path, None);
    }

    #[test]
    fn unreadable_root_certificate_is_an_error() {
        assert!(matches!(
            default_client_config(Some("/does/not/exist.pem")),
            Err(ShopsterError::DatabaseConnectionError(_))
        ));
    }
}
