//! Issue #74: pooled connections must use TLS. The server here accepts `hostssl` only.

mod common;

use std::sync::Arc;

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use stec_shopster::rustls;
use stec_shopster::rustls::pki_types::CertificateDer;
use stec_shopster::rustls::pki_types::pem::PemObject;
use stec_shopster::rustls::{ClientConfig, RootCertStore};
use stec_shopster::{DatabaseSelector, Shopster};
use stec_tenet::Tenet;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::{ImageExt, runners::AsyncRunner};

const ENABLE_TLS: &str = r#"#!/bin/sh
set -e
cp /certs/server.crt /certs/server.key "$PGDATA/"
chmod 600 "$PGDATA/server.key"
echo "ssl = on" >> "$PGDATA/postgresql.conf"
printf 'local all all trust\nhostssl all all all md5\n' > "$PGDATA/pg_hba.conf"
"#;

fn certificate_authority() -> (String, Issuer<'static, KeyPair>) {
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    // Distinct from the server certificate's name, or OpenSSL takes that for self-signed.
    params
        .distinguished_name
        .push(DnType::CommonName, "Shopster test CA");
    let pem = params.self_signed(&key).unwrap().pem();
    (pem, Issuer::new(params, key))
}

#[tokio::test]
async fn pool_connects_to_a_hostssl_only_server_and_verifies_the_certificate() {
    let (ca_pem, issuer) = certificate_authority();
    let server_key = KeyPair::generate().unwrap();
    let server_cert = CertificateParams::new(vec!["127.0.0.1".to_string()])
        .unwrap()
        .signed_by(&server_key, &issuer)
        .unwrap();

    let node = Postgres::default()
        .with_copy_to("/certs/server.crt", server_cert.pem().into_bytes())
        .with_copy_to("/certs/server.key", server_key.serialize_pem().into_bytes())
        .with_copy_to(
            "/docker-entrypoint-initdb.d/tls.sh",
            ENABLE_TLS.as_bytes().to_vec(),
        )
        .start()
        .await
        .unwrap();
    let port = node.get_host_port_ipv4(5432).await.unwrap();

    let directory = std::env::temp_dir();
    let ca_path = directory.join(format!("shopster-ca-{}.pem", std::process::id()));
    std::fs::write(&ca_path, &ca_pem).unwrap();

    // Tenet and the shop need separate databases: both own a table called `users`.
    let server = format!("postgres://postgres:postgres@127.0.0.1:{port}");
    let base = format!("{server}/template1");
    let tenet_url = format!("{server}/postgres?sslmode=require");
    // Tenet verifies the certificate too, and has its own TLS configuration.
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(ca_pem.as_bytes()).unwrap())
        .unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tenet_tls = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let shop_with = |url: String| {
        let builder = Tenet::builder(tenet_url.clone())
            .encryption_key(common::tenet_key())
            .tls_config(tenet_tls.clone());
        async move {
            let selector = DatabaseSelector::new(builder.connect().await.unwrap());
            let tenant = selector.add_default(url).await.unwrap();
            (Shopster::new(selector), tenant)
        }
    };

    // `require` is what libpq (migrations) and the pool both have to honour.
    let trusted = format!("{base}?sslmode=require&sslrootcert={}", ca_path.display());
    let (shop, tenant) = shop_with(trusted).await;
    shop.settings(tenant)
        .unwrap()
        .get_all()
        .await
        .expect("pooled TLS connection");

    // libpq's `require` without sslrootcert does not verify, so migrations pass here and
    // only the pool can reject the unknown CA.
    let untrusted = format!("{base}?sslmode=require");
    let (shop, tenant) = shop_with(untrusted).await;
    assert!(
        shop.settings(tenant).unwrap().get_all().await.is_err(),
        "unknown CA must be rejected"
    );

    let _ = std::fs::remove_file(ca_path);
}
