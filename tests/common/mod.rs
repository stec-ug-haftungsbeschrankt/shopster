// Every test binary uses only some of these helpers.
#![allow(dead_code)]

use diesel::prelude::*;
use diesel::sql_query;
use stec_tenet::{EncryptionKey, Tenet};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::core::Mount;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ContainerRequest, ImageExt};
use uuid::Uuid;

/// Keep in sync with `image` in tests/start-postgres.sh.
const POSTGRES_TAG: &str = "16-alpine";

/// Set by the nextest setup script, which starts one server for the whole run.
const SERVER_URL_VARIABLE: &str = "SHOPSTER_TEST_POSTGRES_URL";

/// The PostgreSQL image of all test containers. The data directory is a tmpfs, so
/// that no anonymous volume is left behind.
pub fn postgres_image() -> ContainerRequest<Postgres> {
    Postgres::default()
        .with_tag(POSTGRES_TAG)
        .with_mount(Mount::tmpfs_mount("/var/lib/postgresql/data"))
}

/// The server a test runs against. Tests get isolation through databases of their
/// own on it, not through a server of their own.
struct Server {
    url: String,
    /// Only without the setup script (`cargo test`). Dropping it removes the
    /// container, so it must live as long as the test and never in a `static`.
    _container: Option<ContainerAsync<Postgres>>,
}

async fn server() -> Server {
    if let Ok(url) = std::env::var(SERVER_URL_VARIABLE) {
        return Server {
            url,
            _container: None,
        };
    }
    let container = postgres_image()
        .start()
        .await
        .expect("Unable to create Postgres container");
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    Server {
        url: format!("postgres://postgres:postgres@127.0.0.1:{port}"),
        _container: Some(container),
    }
}

impl Server {
    /// Creates an empty Tenet database for one test.
    fn create_tenet_database(&self) -> String {
        let name = format!("stec_tenet_test_{}", Uuid::new_v4().simple());
        let mut admin = PgConnection::establish(&format!("{}/postgres", self.url))
            .expect("Unable to connect to the test server");
        sql_query(format!("CREATE DATABASE \"{name}\""))
            .execute(&mut admin)
            .expect("Unable to create tenet database");
        format!("{}/{name}", self.url)
    }

    /// A database that does not exist yet; Shopster creates it on first access.
    fn unique_shopster_database_url(&self) -> String {
        format!(
            "{}/stec_shopster_test_{}",
            self.url,
            Uuid::new_v4().simple()
        )
    }
}

/// The key all tests use, so that several `Tenet` instances on one database can read
/// each other's connection strings.
pub fn tenet_key() -> EncryptionKey {
    EncryptionKey::new([7; 32])
}

pub async fn tenet(connection_string: String) -> Tenet {
    Tenet::try_new_with_key(connection_string, tenet_key())
        .await
        .expect("Unable to initialize Tenet")
}

pub async fn test_harness<F, Fut>(test_code: F)
where
    F: FnOnce(String, String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let server = server().await;
    let shopster_connection_string = server.unique_shopster_database_url();

    test_code(server.create_tenet_database(), shopster_connection_string).await;
}

pub async fn test_harness_two_tenants<F, Fut>(test_code: F)
where
    F: FnOnce(String, String, String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let server = server().await;
    let shopster_connection_string1 = server.unique_shopster_database_url();
    let shopster_connection_string2 = server.unique_shopster_database_url();

    test_code(
        server.create_tenet_database(),
        shopster_connection_string1,
        shopster_connection_string2,
    )
    .await;
}
