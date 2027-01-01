//! # Shopster: E-commerce Database Layer
//!
//! Shopster is a comprehensive Rust database abstraction layer for multi-tenant e-commerce systems.
//! It provides type-safe, ergonomic APIs for managing customers, products, orders, baskets, and shop
//! settings using PostgreSQL as the backend.
//!
//! ## Features
//!
//! - **Multi-tenant Support**: Built-in tenant isolation for managing multiple shops
//! - **E-commerce Models**: Customers, Products, Shopping Baskets, Orders, Warehouse inventory
//! - **Type Safety**: Leverages Rust's type system for compile-time guarantees
//! - **PostgreSQL Backend**: Uses Diesel ORM for type-safe database interactions
//! - **Connection Pooling**: Efficient async connection management with bb8
//!
//! ## Quick Start
//!
//! ```no_run
//! use stec_shopster::{DatabaseSelector, Shopster};
//! use stec_tenet::{EncryptionKey, Tenet};
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! // The key Tenet encrypts the storage connection strings with: 64 hex digits.
//! let key = EncryptionKey::from_hex(&std::env::var("TENET_KEY")?)?;
//! let tenet = Tenet::try_new_with_key("postgres://localhost/tenet_db".to_string(), key).await?;
//! let selector = DatabaseSelector::new(tenet);
//! let tenant_id = selector
//!     .add_default("postgres://localhost/shopster_db".to_string())
//!     .await?;
//! let shopster = Shopster::new(selector);
//! let customers = shopster.customers(tenant_id)?.get_all().await?;
//! # Ok(())
//! # }
//! ```
//!
//! ## Architecture Overview
//!
//! Shopster implements a layered architecture:
//!
//! - **Public API Layer** (`Shopster` struct): Entry point for business logic
//! - **Domain Modules**: Each module (customers, products, etc.) encapsulates domain logic
//! - **Database Layer** (`postgresql/`): Diesel-based async database operations
//! - **Schema Layer** (`schema.rs`): Diesel table! macros and database schema definitions
//!
//! All operations are tenant-aware through a unique `Uuid` tenant_id.

extern crate diesel;
#[macro_use]
extern crate diesel_migrations;

pub mod baskets;
pub mod coupons;
pub mod customers;
pub mod error;
pub mod orders;
pub mod payment_attempts;
mod postgresql;
pub mod products;
mod schema;
pub mod secrets;
pub mod settings;
mod tls;
mod validation;
pub mod warehouse;
pub use orders::OrderStatus;
pub use orders::PaymentStatus;
/// Re-exported for [`DatabaseSelector::with_tls_config`].
pub use rustls;
pub use validation::{MAX_ITEM_QUANTITY, MAX_PAGE_SIZE, MAX_PASSWORD_LENGTH, MIN_PASSWORD_LENGTH};

#[doc(hidden)]
pub use postgresql::dborder::DbOrderStatus;
#[doc(hidden)]
pub use postgresql::dborder::DbPaymentStatus;

use diesel::PgConnection;
use diesel::prelude::*;
use diesel_async::AsyncPgConnection;
use diesel_async::pooled_connection::bb8::Pool;
use diesel_migrations::EmbeddedMigrations;

use crate::diesel_migrations::MigrationHarness;
use crate::postgresql::{DatabaseHelper, redact_connection_string};
use error::ShopsterError;
use log::info;
use log::warn;
use secrets::SecretKey;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use stec_tenet::{Tenet, TenetError};
use tokio::sync::{Mutex, OnceCell};
use uuid::Uuid;

use baskets::Baskets;
use coupons::Coupons;
use customers::Customers;
use orders::Orders;
use payment_attempts::PaymentAttempts;
use products::Products;
use settings::Settings;
use warehouse::Warehouse;

pub(crate) type DbPool = Pool<AsyncPgConnection>;

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

/// A connection pool that is created at most once, even under concurrent access.
type PoolCell = Arc<OnceCell<DbPool>>;

/// Manages database connections for multiple tenants in a multi-tenant system.
///
/// `DatabaseSelector` handles tenant-to-database mapping, connection pooling, and
/// automatic schema migrations. It maintains a cache of connection pools, creating
/// new pools on-demand when a tenant is first accessed.
///
/// The cache map itself is only locked briefly to fetch-or-insert a per-tenant
/// `PoolCell`; the expensive work (tenant lookup, `CREATE DATABASE`, running
/// migrations, building the pool) happens inside that cell's `get_or_try_init`,
/// so concurrent lookups for *different* tenants don't block each other.
#[derive(Debug)]
pub struct DatabaseSelector {
    tenants: Tenet,
    database_cache: Mutex<HashMap<Uuid, PoolCell>>,
    secret_key: Option<SecretKey>,
    tls_config: Option<rustls::ClientConfig>,
    pool_settings: PoolSettings,
}

/// Limits of the connection pool that is created for every tenant.
///
/// The defaults are the ones of bb8: at most 10 connections per tenant, idle connections
/// are closed after 10 minutes and waiting for a connection fails after 30 seconds.
/// Keep `tenants * max_size` below the `max_connections` of the PostgreSQL server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolSettings {
    /// Highest number of connections of one tenant; must not be zero.
    pub max_size: u32,
    /// Idle connections are closed after this time; `None` keeps them.
    pub idle_timeout: Option<Duration>,
    /// How long to wait for a connection; must not be zero.
    pub connection_timeout: Duration,
}

impl Default for PoolSettings {
    fn default() -> Self {
        PoolSettings {
            max_size: 10,
            idle_timeout: Some(Duration::from_secs(600)),
            connection_timeout: Duration::from_secs(30),
        }
    }
}

impl DatabaseSelector {
    /// Creates a new `DatabaseSelector` with the given tenant service.
    pub fn new(tenet: Tenet) -> Self {
        DatabaseSelector {
            tenants: tenet,
            database_cache: Mutex::new(HashMap::new()),
            secret_key: None,
            tls_config: None,
            pool_settings: PoolSettings::default(),
        }
    }

    /// Sets the limits of the per-tenant connection pools, see [`PoolSettings`].
    pub fn with_pool_settings(mut self, settings: PoolSettings) -> Self {
        self.pool_settings = settings;
        self
    }

    /// Sets the key used to encrypt secret settings (see [`secrets`]). Without a key,
    /// `Settings::get_secret` / `set_secret` return an error instead of storing plaintext.
    pub fn with_secret_key(mut self, key: SecretKey) -> Self {
        self.secret_key = Some(key);
        self
    }

    /// Replaces the TLS configuration of the pooled connections, e.g. to trust a private
    /// CA or to present a client certificate.
    ///
    /// By default the server certificate and host name are verified against the operating
    /// system's trust store plus `sslrootcert` from the connection string. Migrations and
    /// `CREATE DATABASE` use libpq and are configured through the connection string only.
    pub fn with_tls_config(mut self, config: rustls::ClientConfig) -> Self {
        self.tls_config = Some(config);
        self
    }

    /// Registers and initializes the default database under a new, random tenant ID.
    ///
    /// The ID is not stored anywhere: a host that keeps references to it, or restarts,
    /// should use [`add_default_with_id`](Self::add_default_with_id) instead.
    pub async fn add_default(&self, connection_string: String) -> Result<Uuid, ShopsterError> {
        let tenant_id = Uuid::new_v4();
        self.add_default_with_id(tenant_id, connection_string)
            .await?;
        Ok(tenant_id)
    }

    /// Registers and initializes the default database under the given tenant ID.
    ///
    /// Creates the database if it is missing, runs the migrations and caches the pool.
    /// The entry is not backed by Tenet: after [`invalidate`](Self::invalidate) it has to
    /// be registered again.
    pub async fn add_default_with_id(
        &self,
        tenant_id: Uuid,
        connection_string: String,
    ) -> Result<(), ShopsterError> {
        info!("Initializing default Database");

        let pool = self.initialize_database(&connection_string).await?;
        let cell = Arc::new(OnceCell::new_with(Some(pool)));
        self.database_cache.lock().await.insert(tenant_id, cell);

        Ok(())
    }

    /// Forgets the cached pool of a tenant, so that the next access reads the tenant and
    /// its storage from Tenet again. Call this after deleting a tenant or moving its
    /// database. Returns `false` if nothing was cached.
    ///
    /// Handlers that are running keep their connection until they are done.
    pub async fn invalidate(&self, tenant_id: Uuid) -> bool {
        self.database_cache
            .lock()
            .await
            .remove(&tenant_id)
            .is_some()
    }

    /// Number of tenants that currently have an entry in the pool cache.
    pub async fn cached_tenants(&self) -> usize {
        self.database_cache.lock().await.len()
    }

    /// Retrieves or creates a connection pool for the given tenant.
    ///
    /// Caches pools per tenant. On first access: fetches tenant metadata,
    /// creates the database if missing, runs migrations, and caches the pool.
    /// A failed initialization leaves nothing in the cache.
    pub async fn get_storage_for_tenant(&self, tenant_id: Uuid) -> Result<DbPool, ShopsterError> {
        let cell = {
            let mut cache = self.database_cache.lock().await;
            cache
                .entry(tenant_id)
                .or_insert_with(|| Arc::new(OnceCell::new()))
                .clone()
        };

        let result = cell
            .get_or_try_init(|| async {
                info!("Initializing Database");

                let tenant =
                    self.tenants
                        .get_tenant_by_id(tenant_id)
                        .await
                        .map_err(|e| match e {
                            TenetError::NotFoundError => ShopsterError::TenantNotFoundError,
                            other => other.into(),
                        })?;
                let storages = tenant.get_storages().await?;

                let connection_string = storages
                    .first()
                    .and_then(|storage| storage.connection_string.clone())
                    .ok_or(ShopsterError::TenantStorageNotFound)?;

                info!(
                    "Tenant database: {}",
                    redact_connection_string(&connection_string)
                );

                self.initialize_database(&connection_string).await
            })
            .await
            .cloned();

        if result.is_err() {
            let mut cache = self.database_cache.lock().await;
            // Only drop our own, still empty entry: another call may have replaced or
            // initialized it in the meantime.
            if cache
                .get(&tenant_id)
                .is_some_and(|cached| Arc::ptr_eq(cached, &cell) && !cached.initialized())
            {
                cache.remove(&tenant_id);
            }
        }

        result
    }

    /// Creates the database if missing, migrates it and builds its connection pool.
    async fn initialize_database(&self, connection_string: &str) -> Result<DbPool, ShopsterError> {
        if !DatabaseHelper::is_database_exists(connection_string)? {
            info!("Database does not exist, creating it...");
            if let Err(e) = DatabaseHelper::create_database(connection_string) {
                // Another instance may have created it in the meantime; anything
                // else (permissions, bad URL, ...) is a hard failure.
                if !DatabaseHelper::is_database_exists(connection_string).unwrap_or(false) {
                    return Err(e);
                }
                warn!("Database was created concurrently: {:?}", e);
            }
        }

        {
            let mut sync_conn = PgConnection::establish(connection_string)
                .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;
            // A failed migration must not produce a cached pool for a half-migrated
            // schema. The next call retries from scratch.
            sync_conn
                .run_pending_migrations(MIGRATIONS)
                .map_err(|e| ShopsterError::DatabaseMigrationError(e.to_string()))?;
            info!("Shopster Database migrations successfully executed.");
        }

        let settings = self.pool_settings;
        if settings.max_size == 0 || settings.connection_timeout.is_zero() {
            return Err(ShopsterError::InvalidOperationError(
                "Pool size and connection timeout must not be zero".to_string(),
            ));
        }
        let manager = tls::connection_manager(connection_string, self.tls_config.as_ref())?;
        Pool::builder()
            .max_size(settings.max_size)
            .idle_timeout(settings.idle_timeout)
            .connection_timeout(settings.connection_timeout)
            .build(manager)
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))
    }
}

/// A handle to one tenant's storage: the owning [`DatabaseSelector`] plus the tenant id.
///
/// Every domain handler (`Baskets`, `Orders`, ...) carries one, so no process-wide state
/// is needed and several `Shopster` instances can coexist in one process.
#[derive(Debug, Clone)]
pub struct TenantDb {
    selector: Arc<DatabaseSelector>,
    tenant_id: Uuid,
}

impl TenantDb {
    /// Creates a handle for `tenant_id` backed by `selector`.
    pub fn new(selector: Arc<DatabaseSelector>, tenant_id: Uuid) -> Self {
        TenantDb {
            selector,
            tenant_id,
        }
    }

    /// The tenant this handle belongs to.
    pub fn tenant_id(&self) -> Uuid {
        self.tenant_id
    }

    /// Acquires (or lazily creates) the connection pool for this tenant.
    pub(crate) async fn pool(&self) -> Result<DbPool, ShopsterError> {
        self.selector.get_storage_for_tenant(self.tenant_id).await
    }

    /// Returns the configured secret-settings key.
    pub(crate) fn secret_key(&self) -> Result<&SecretKey, ShopsterError> {
        self.selector.secret_key.as_ref().ok_or_else(|| {
            ShopsterError::InvalidOperationError(
                "No secret key configured: call DatabaseSelector::with_secret_key".to_string(),
            )
        })
    }
}

/// The main entry point for accessing Shopster functionality.
///
/// `Shopster` provides a unified interface to access domain modules for a specific tenant.
///
/// # Example
///
/// ```no_run
/// # use stec_shopster::{DatabaseSelector, Shopster};
/// # async fn demo(selector: DatabaseSelector, tenant_id: uuid::Uuid, customer_id: uuid::Uuid)
/// # -> Result<(), stec_shopster::error::ShopsterError> {
/// let shopster = Shopster::new(selector);
/// let customer = shopster.customers(tenant_id)?.get(customer_id).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Shopster {
    selector: Arc<DatabaseSelector>,
}

impl Shopster {
    /// Creates a new `Shopster` instance owning the given database selector.
    ///
    /// Each instance is fully independent: creating several (e.g. with different
    /// Tenet backends) in one process is supported.
    pub fn new(database_selector: DatabaseSelector) -> Self {
        Shopster {
            selector: Arc::new(database_selector),
        }
    }

    /// Creates a `Shopster` sharing an already reference-counted selector.
    pub fn from_shared(database_selector: Arc<DatabaseSelector>) -> Self {
        Shopster {
            selector: database_selector,
        }
    }

    fn tenant_db(&self, tenant_id: Uuid) -> TenantDb {
        TenantDb::new(self.selector.clone(), tenant_id)
    }

    /// Gets a `Baskets` handler for managing shopping carts.
    pub fn baskets(&self, tenant_id: Uuid) -> Result<Baskets, ShopsterError> {
        Ok(Baskets::new(self.tenant_db(tenant_id)))
    }

    /// Gets a `Coupons` handler for discount coupon management.
    pub fn coupons(&self, tenant_id: Uuid) -> Result<Coupons, ShopsterError> {
        Ok(Coupons::new(self.tenant_db(tenant_id)))
    }

    /// Gets a `Customers` handler for customer management.
    pub fn customers(&self, tenant_id: Uuid) -> Result<Customers, ShopsterError> {
        Ok(Customers::new(self.tenant_db(tenant_id)))
    }

    /// Gets a `Products` handler for product catalog management.
    pub fn products(&self, tenant_id: Uuid) -> Result<Products, ShopsterError> {
        Ok(Products::new(self.tenant_db(tenant_id)))
    }

    /// Gets an `Orders` handler for order management and processing.
    pub fn orders(&self, tenant_id: Uuid) -> Result<Orders, ShopsterError> {
        Ok(Orders::new(self.tenant_db(tenant_id)))
    }

    /// Gets a `Settings` handler for shop configuration.
    pub fn settings(&self, tenant_id: Uuid) -> Result<Settings, ShopsterError> {
        Ok(Settings::new(self.tenant_db(tenant_id)))
    }

    /// Gets a `Warehouse` handler for inventory management.
    pub fn warehouse(&self, tenant_id: Uuid) -> Result<Warehouse, ShopsterError> {
        Ok(Warehouse::new(self.tenant_db(tenant_id)))
    }

    /// Gets a `PaymentAttempts` handler for recording and querying failed payment attempts.
    pub fn payment_attempts(&self, tenant_id: Uuid) -> Result<PaymentAttempts, ShopsterError> {
        Ok(PaymentAttempts::new(self.tenant_db(tenant_id)))
    }
}

/// Compiles the examples in the README as part of `cargo test --doc`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
