# Shopster

Database Layer for shop system with tenant support.

## Overview

Shopster is a Rust-based database abstraction layer designed for e-commerce systems with multi-tenant support. It provides a clean, type-safe API for managing customers, products, orders, baskets, and shop settings using PostgreSQL as the backend database.

## Account tokens

Password reset and e-mail verification use one-time tokens. Shopster stores only their hash; the host sends the token by e-mail.

- `request_password_reset(email)` returns `Some(token)`, or `None` for an unknown address. Answer the user the same way in both cases. `reset_password(token, new_password)` works once, within one hour.
- `request_email_verification(id)` and `verify_email(token)`: valid for 48 hours and only for the current address.
- `set_password(id, new_password)` needs no token and is meant for administrators.

## Connection pools

`DatabaseSelector::with_pool_settings` limits the pool of each tenant. Call `invalidate(tenant_id)` after a tenant was deleted or its database moved. `add_default_with_id` registers a default database under an ID that stays the same across restarts.

## Features

- **Multi-tenant Support**: Built-in tenant isolation for managing multiple shops
- **Comprehensive E-commerce Models**: Support for:
    - Customers and customer management
    - Products with tags and images
    - Shopping baskets
    - Order processing
    - Shop settings and configuration
- **PostgreSQL Backend**: Uses Diesel ORM for type-safe database interactions
- **Type-safe**: Leverages Rust's type system for compile-time guarantees

## Quick Start

The crate is called `stec_shopster` and its API is async.

### Basic Example

```rust,no_run
use stec_shopster::{DatabaseSelector, Shopster};
use stec_tenet::{EncryptionKey, Tenet};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tenant management
    // Tenet encrypts the storage connection strings with this key (64 hex digits).
    let key = EncryptionKey::from_hex(&std::env::var("TENET_KEY")?)?;
    let tenet = Tenet::try_new_with_key("postgres://localhost/tenet_db".to_string(), key).await?;

    // Create a database selector and add the default database
    let selector = DatabaseSelector::new(tenet);
    let tenant_id = selector
        .add_default("postgres://localhost/shopster_db".to_string())
        .await?;

    // Initialize Shopster
    let shopster = Shopster::new(selector);

    // Access modules
    let _customers = shopster.customers(tenant_id)?;
    let _products = shopster.products(tenant_id)?;
    let _baskets = shopster.baskets(tenant_id)?;
    Ok(())
}
```

### Customer Management

```rust,no_run
use stec_shopster::Shopster;
use stec_shopster::customers::Customer;
use stec_tenet::password_hash_algorithm::PasswordHashAlgorithm;
use uuid::Uuid;

async fn customer_example(shopster: &Shopster, tenant_id: Uuid) -> Result<(), Box<dyn std::error::Error>> {
    let customers = shopster.customers(tenant_id)?;

    // Create a new customer. The password needs 8 to 128 characters.
    let customer = Customer {
        id: Uuid::new_v4(),
        email: "user@example.com".to_string(),
        email_verified: false,
        encryption_mode: PasswordHashAlgorithm::Argon2,
        password: "secure_password".to_string(),
        full_name: "John Doe".to_string(),
        created_at: chrono::Utc::now().naive_utc(),
        updated_at: None,
    };
    let _created = customers.insert(&customer).await?;

    // Authenticate (e-mail addresses are not case sensitive)
    let _authenticated = customers
        .verify_email_password("User@Example.com".to_string(), "secure_password")
        .await?;

    // Search
    let _results = customers.search_customers("john").await?;
    Ok(())
}
```

### Shopping Cart Operations

```rust,no_run
use stec_shopster::Shopster;
use stec_shopster::error::ShopsterError;
use uuid::Uuid;

async fn basket_example(shopster: &Shopster, tenant_id: Uuid, product_id: i64) -> Result<(), ShopsterError> {
    let baskets = shopster.baskets(tenant_id)?;
    let basket_id = baskets.add_basket().await?;

    // One position per product: adding it again replaces the quantity.
    baskets.add_product_to_basket(basket_id, product_id, 2).await?;

    for item in baskets.get_products_with_details(basket_id).await? {
        println!("{}: {}", item.product.title, item.quantity);
    }

    let (total_cents, currency) = baskets.calculate_basket_total(basket_id).await?;
    println!("Total: {currency} {}", total_cents as f64 / 100.0);
    Ok(())
}
```

### Product Management

```rust,no_run
use stec_shopster::Shopster;
use stec_shopster::error::ShopsterError;
use stec_shopster::products::{Price, Product};
use uuid::Uuid;

async fn product_example(shopster: &Shopster, tenant_id: Uuid) -> Result<(), ShopsterError> {
    let products = shopster.products(tenant_id)?;

    let product = Product {
        id: 0,
        article_number: "SKU-001".to_string(),
        gtin: "1234567890123".to_string(),
        title: "Laptop".to_string(),
        short_description: "High-performance laptop".to_string(),
        description: "Full spec laptop".to_string(),
        tags: vec!["electronics".to_string(), "computers".to_string()],
        image_url: "https://example.com/laptop.jpg".to_string(),
        additional_images: vec![],
        price: Some(Price {
            amount: 99900, // 999.00 USD
            currency: "USD".to_string(),
        }),
        weight: 2000,
        created_at: chrono::Utc::now().naive_utc(),
        updated_at: None,
    };
    let created = products.insert(&product).await?;

    let _all = products.get_all().await?;

    let mut updated = products.get(created.id).await?;
    updated.price = Some(Price { amount: 89900, currency: "USD".to_string() });
    products.update(&updated).await?;
    Ok(())
}
```

### Inventory Management

```rust,no_run
use stec_shopster::Shopster;
use stec_shopster::error::ShopsterError;
use stec_shopster::warehouse::WarehouseItem;
use uuid::Uuid;

async fn warehouse_example(shopster: &Shopster, tenant_id: Uuid) -> Result<(), ShopsterError> {
    let warehouse = shopster.warehouse(tenant_id)?;

    let item = WarehouseItem {
        id: 0,
        product_id: 42,
        in_stock: 100,
        reserved: 10,
        low_stock_threshold: Some(5),
        created_at: chrono::Utc::now().naive_utc(),
        updated_at: None,
    };
    let created = warehouse.insert(&item).await?;
    println!("Available: {}", created.available()); // 90

    for item in warehouse.get_all().await? {
        println!("Product {}: {} available", item.product_id, item.available());
    }
    Ok(())
}
```

### Coupons

```rust,no_run
use stec_shopster::Shopster;
use stec_shopster::error::ShopsterError;
use uuid::Uuid;

async fn coupon_example(shopster: &Shopster, tenant_id: Uuid) -> Result<(), ShopsterError> {
    let coupons = shopster.coupons(tenant_id)?;

    // 10 % off, usable 100 times. Codes are not case sensitive.
    coupons.insert("SUMMER".to_string(), Some(10), None, None, None, None, Some(100)).await?;

    // `validate` only checks, `redeem` atomically counts one use.
    let _coupon = coupons.redeem("summer").await?;
    Ok(())
}
```

## Usage Examples

See the `examples/` directory for complete working examples:

- `basic_setup.rs` - Initialization and setup
- `customer_workflow.rs` - Customer lifecycle management
- `shopping_workflow.rs` - Shopping cart operations
- `product_management.rs` - Product catalog management

Run examples with:
```bash
cargo run --example basic_setup
cargo run --example customer_workflow
cargo run --example shopping_workflow
cargo run --example product_management
```

## Project Structure

- `src/lib.rs` - Main entry point and Shopster struct
- `src/postgresql/` - PostgreSQL/Diesel-specific database implementations
- `src/baskets.rs` - Shopping basket domain logic
- `src/customers.rs` - Customer domain logic
- `src/orders.rs` - Order processing logic
- `src/products.rs` - Product catalog logic
- `src/settings.rs` - Configuration and settings
- `src/warehouse.rs` - Inventory management
- `src/schema.rs` - Database schema definitions
- `src/error.rs` - Error types
- `migrations/` - Database migrations
- `tests/` - Integration tests

## Architecture

Shopster implements a layered, multi-tenant architecture:

1. **Public API Layer** (`Shopster` and domain handlers) - Business logic interface
2. **Domain Layer** (customers, products, orders, etc.) - Core domain logic and data transformations
3. **Database Layer** (`postgresql/`) - Low-level Diesel operations
4. **Schema Layer** (`schema.rs`) - Diesel table definitions

**Multi-tenancy**: Every operation is tenant-aware through a `Uuid` tenant_id parameter, ensuring complete data isolation.

See `docs/ARCHITECTURE.md` for detailed architecture documentation.

## Prerequisites

- Rust 1.95 or newer
- Docker (for running tests)
- PostgreSQL 13+

## Installation

Add Shopster to your `Cargo.toml`:

```toml
[dependencies]
stec_shopster = "0.9"
stec_tenet = "0.5"
```

## Configuration

Create a `.env` file in the project root:

```text
DATABASE_URL=postgres://user:password@localhost/shopster_db
TENET_DATABASE_URL=postgres://user:password@localhost/tenet_db
TENET_KEY=<64 hex digits, openssl rand -hex 32>
RUST_LOG=info
```

### Tenet

Tenant metadata comes from [`stec_tenet`](https://crates.io/crates/stec_tenet) 0.5, which needs a
database of its own. It stores the tenant connection strings encrypted, so build it with
`Tenet::try_new_with_key` (or `Tenet::builder(..).encryption_key(..)`). Without the key, accessing
a tenant fails with `ShopsterError::TenetError`. Keep the key in a secret manager: a lost key
cannot be recovered. It is not the same key as the one for secret settings below.

Tenet connects with TLS rules of its own: whenever TLS is used it verifies the server
certificate, and it reads neither `sslrootcert` nor the `PG*` environment variables. For a
private certificate authority pass a configuration to `TenetBuilder::tls_config`.

### Secrets and security

- **Secret settings** (`stripe_secret_api_key`, `stripe_webhook_secret`, `sendgrid_api_key`) are
  encrypted at rest with AES-256-GCM. Supply a 32-byte key from your own secret store when you
  build the selector; the key is never written to the tenant database:

  ```rust,no_run
  use stec_shopster::secrets::SecretKey;
  use stec_shopster::{DatabaseSelector, Shopster};

  async fn secrets_example(tenet: stec_tenet::Tenet, tenant_id: uuid::Uuid) -> Result<(), Box<dyn std::error::Error>> {
      let key = SecretKey::from_hex(&std::env::var("SHOPSTER_SECRET_KEY")?)?; // openssl rand -hex 32
      let selector = DatabaseSelector::new(tenet).with_secret_key(key);
      let shopster = Shopster::new(selector);

      let settings = shopster.settings(tenant_id)?;
      settings.set_secret("stripe_webhook_secret", "whsec_...").await?;
      let _secret = settings.get_secret("stripe_webhook_secret").await?;
      Ok(())
  }
  ```

  Secrets are not returned by `Settings::get_all`, and `Setting::value` is empty for them. When
  upgrading, run `Settings::encrypt_legacy_secrets()` once per tenant to encrypt values that were
  stored in plaintext before.
- **Passwords** are hashed with Argon2id (19 MiB, 2 passes, 1 lane). Hashes created by older
  versions (Argon2i) keep working and are upgraded transparently on the next successful login.
  Unknown e-mail and wrong password produce the same `AuthenticationError`.
- **Tenant databases**: a failed `CREATE DATABASE` or migration makes `get_storage_for_tenant`
  return an error (and is retried on the next call) instead of silently running on a broken
  schema. Database names must consist of letters, digits, `_` and `-` (max. 63 characters).
  Only host, port and database name of a connection string are logged.
- Never commit `.env`; copy `.env.example` instead.

### TLS

Pooled connections verify the server certificate and host name whenever TLS is used, against
the system trust store plus `sslrootcert=<pem file>` from the connection string:

```text
postgres://user:password@db.example.com/shop?sslmode=verify-full&sslrootcert=/etc/shopster/ca.pem
```

`sslmode=disable` turns TLS off; the default `prefer` uses it if the server offers it, so use
`require` or `verify-full` outside of local development. Migrations and `CREATE DATABASE` use
libpq and follow libpq's own rules for `sslmode`. For other trust anchors or client
certificates pass a `rustls::ClientConfig` to `DatabaseSelector::with_tls_config`.

## Orders and stock

- A new order needs the status `New`, both addresses and at least one item with a quantity of
  1 to 1,000,000, a non-negative price and one common currency. Prices are stored as passed
  in; they are not compared with the product catalog.
- Inserting an order reserves stock and fails with `InsufficientStock` if not enough units are
  unreserved. Every sellable product needs a warehouse entry.
- `ReadyToShip -> Shipping` books the goods out (`in_stock` and `reserved` go down).
  Cancelling before that releases the reservation; returns after shipping are booked
  explicitly in the warehouse.
- `Orders::update` never writes payment or discount fields. Use `update_payment_status` and
  `set_payment_reference`. The items of an order cannot be changed.
- Payment status changes: `Pending` to `Paid` or `Failed`, `Failed` to `Pending` or `Paid`,
  `Paid` to `Refunded`. Repeating the current status does nothing.
- Only `New` or `Cancelled` orders with payment `Pending` or `Failed` can be deleted.

## Input rules

| Input | Rule |
| --- | --- |
| E-mail | stored trimmed and in lower case, unique |
| Password | 8 to 128 characters (when it is set, not at login) |
| Product | title and price required; price and weight not negative; currency like `EUR` |
| Tags, images | must not contain `\|` |
| Stock | not negative; `update_by_product_id` never changes `reserved` |
| Coupon | exactly one of percent (0 to 100) or amount (with currency); `max_uses` positive |
| Pagination | pages start at 1, at most 200 rows per call, 50 by default |

## Database Setup

Run migrations using Diesel CLI:

```bash
cargo install diesel_cli --no-default-features --features postgres
diesel migration run
```

## Testing

Tests use Docker containers for PostgreSQL. Requirements:

- Docker running
- `cargo-nextest` installed

Install test tools:
```bash
cargo install cargo-nextest --locked
```

Run tests:
```bash
cargo nextest run
cargo test --doc
```

Generate test coverage:
```bash
cargo install cargo-llvm-cov
cargo llvm-cov nextest
```

## API Documentation

Generate and view complete API documentation:

```bash
cargo doc --open
```

## Common Patterns

### Tenant-aware Operations

All Shopster operations require a `tenant_id`:

```rust,no_run
use stec_shopster::{Shopster, error::ShopsterError};

fn handlers(shopster: &Shopster, tenant_id: uuid::Uuid) -> Result<(), ShopsterError> {
    let _customers = shopster.customers(tenant_id)?;
    let _baskets = shopster.baskets(tenant_id)?;
    let _orders = shopster.orders(tenant_id)?;
    Ok(())
}
```

### Error Handling

Shopster uses `ShopsterError` enum for all operations:

```rust
use stec_shopster::customers::Customers;

async fn show_customer(customers: &Customers, customer_id: uuid::Uuid) {
    match customers.get(customer_id).await {
        Ok(customer) => println!("Found: {}", customer.email),
        Err(e) => eprintln!("Error: {}", e),
    }
}
```

### Connection Pooling

Shopster automatically manages connection pooling through bb8. Connections are acquired per operation and returned to the pool automatically.

## CI/CD

This project uses GitHub Actions. `build.yml` checks format, clippy, documentation, the minimum
Rust version, tests and `cargo audit` on pushes and pull requests.

### Releasing

`publish.yml` publishes to crates.io when a version tag is pushed. The tag must match the version
in `Cargo.toml`, and `CHANGELOG.md` needs a matching section:

```bash
git tag v0.9.0 && git push origin v0.9.0
```

## Contributing

Contributions are welcome! Please ensure:

- All tests pass: `cargo nextest run`
- Code is formatted: `cargo fmt`
- No clippy warnings: `cargo clippy`
- Documentation is updated for public APIs

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). Security issues: see [SECURITY.md](SECURITY.md).
