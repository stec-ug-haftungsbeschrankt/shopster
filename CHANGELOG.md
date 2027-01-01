# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

### Tests
- Product lookups, changes, sorting and uniqueness, foreign basket positions and basket expiry.

## [0.10.1]

### Fixed
- `Settings::insert` and `Settings::set_secret` stored every new setting with the id 0, so only one setting could be added to a shop and every further one failed with a unique violation.

## [0.10.0]

### Changed (breaking)
- `Customers::reset_password` takes the token from `request_password_reset` instead of an e-mail address, and `verify_email` takes a token from `request_email_verification` instead of a customer ID. ([#88](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/88))
- `Customers::request_password_reset` returns `Option<String>`; an unknown address is no longer an error.
- `Settings::insert` rejects the reserved secret titles (`settings::RESERVED_SECRET_TITLES`). ([#91](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/91))
- `DatabaseSelector::add_default` creates the database if it is missing.

### Added
- `Customers::set_password` for administrators and `Customers::request_email_verification`.
- Table `customer_tokens` (migration); plain rows with a reserved secret title are flagged secret again.
- `DatabaseSelector::add_default_with_id`, `invalidate`, `cached_tenants`, `with_pool_settings` and `PoolSettings`. ([#105](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/105), [#92](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/92))

### Fixed
- Looking up an unknown tenant no longer leaves an entry in the pool cache. ([#92](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/92))
- `CREATE DATABASE` connects to the `postgres` maintenance database, so it no longer needs a database named like the user. ([#105](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/105))
- A changed e-mail address or password invalidates pending tokens.
- The publish workflow no longer fails if the GitHub release already exists.

### Changed
- Removed the unused internal modules for tags and images and added tests for payment attempts. No change to the public API.

## [0.9.0]

### Changed (breaking)
- Updated to `stec_tenet` 0.5, whose API is asynchronous. `Tenet` is part of Shopster's public API (`DatabaseSelector::new`): create it with `Tenet::try_new_with_key(..).await`.
- Tenet stores storage connection strings encrypted and needs a key to read them. Without one, accessing a tenant returns `ShopsterError::TenetError(TenetError::EncryptionKeyRequired)`.
- `Customer::encryption_mode` has the type `stec_tenet::password_hash_algorithm::PasswordHashAlgorithm` (before: `EncryptionModes`). The stored values are unchanged.
- Shopster's rustls connections use the `aws-lc-rs` provider instead of `ring`, the same as Tenet. A custom `ClientConfig` for `with_tls_config` should use `rustls::crypto::aws_lc_rs::default_provider()`.

### Changed
- Updated all dependencies, among them Diesel 2.4, diesel-async 0.10 and diesel_migrations 2.4.

### Upgrading the Tenet database
Back up the Tenet database first: `stec_tenet` migrates it on connect, older versions cannot use it afterwards, and on the first start with a key it encrypts the existing connection strings. Generate the key with `openssl rand -hex 32` and keep it safe, a lost key cannot be recovered. Read the [Tenet changelog](https://github.com/stec-ug-haftungsbeschrankt/tenet/blob/master/CHANGELOG.md) for the rows that can stop a migration and for the stricter TLS rules.

## [0.8.0]

### Fixed
- Shipping an order (`ReadyToShip -> Shipping`) now lowers `in_stock` together with `reserved`; before, shipped goods became available again. ([#70](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/70))
- Reserving more than `in_stock - reserved` is rejected, so products can no longer be oversold. ([#71](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/71))
- `Orders::update` and `Orders::remove` lock the order and run in one transaction, so concurrent calls cannot release a reservation twice. ([#72](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/72))
- A stale `Order` passed to `Orders::update` no longer overwrites payment data. ([#73](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/73))

- Updates no longer overwrite `created_at`. ([#75](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/75))
- Optional fields can be reset to `None` through updates. ([#76](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/76))
- Merging a basket into itself no longer deletes it; a merge requires both baskets and updates the target's `updated_at`. ([#78](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/78))
- Parallel `add_product_to_basket` calls no longer create duplicate positions. ([#80](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/80))
- `calculate_basket_total` returns an error instead of panicking or wrapping around on overflow. ([#81](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/81))
- Coupons are redeemed atomically, so `max_uses` cannot be exceeded. ([#82](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/82))
- Empty tag and image lists are returned as empty instead of `[""]`. ([#97](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/97))
- Search terms are matched literally, customer search ignores case, page 0 no longer fails and pages are stable. ([#99](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/99))
- All migrations can be reverted. ([#106](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/106))
- The README examples compile. ([#93](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/93))

### Security
- Updated `serde_json` and `url` to fix the advisories reported by `cargo audit`; yanked `serde` and `pin-project-lite` releases were replaced. ([#110](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/110))
- Logs contain only host, port and database of a connection string. ([#103](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/103))
- Publishing runs only for version tags, in its own job, with pinned actions and without `--allow-dirty`. ([#63](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/63), [#90](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/90))
- Pooled connections support TLS and verify the server certificate and host name (they used `NoTls` before). ([#74](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/74))

### Changed (breaking)
- `Orders::update` writes only status, addresses, customer id, contact fields and `updated_at`. Use `update_payment_status` and the new `set_payment_reference` for payment data; discount fields and `created_at` cannot be changed through it.
- Orders and `Warehouse::apply_reserved_delta` fail with the new `ShopsterError::InsufficientStock` if stock is missing. A product without a warehouse entry has no stock (it was created implicitly before): create entries for all sellable products before upgrading. Backorders are not supported.
- If the server offers TLS (`sslmode=prefer`, the default), an untrusted certificate is now an error. Add `sslrootcert=<pem>` to the connection string, use `DatabaseSelector::with_tls_config`, or set `sslmode=disable`.

- New orders need the status `New`, at least one item, quantities of 1 to `MAX_ITEM_QUANTITY`, non-negative prices and a single currency. ([#77](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/77))
- `Orders::update` fails if `order.items` differ from the stored items (before, the change was silently ignored). It clears `customer_id` and contact fields that are `None`.
- `Orders::remove` only deletes `New` or `Cancelled` orders whose payment is `Pending` or `Failed`. ([#94](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/94))
- `Orders::update_payment_status` enforces the allowed transitions. ([#96](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/96))
- E-mail addresses are stored trimmed and in lower case; duplicates return `ConflictError`. ([#86](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/86))
- Passwords need 8 to 128 characters when they are set. Existing shorter passwords still work for login. ([#87](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/87))
- Coupons are validated, codes are stored in upper case, and `increment_use_count` fails for coupons that are expired or used up. ([#83](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/83))
- Products and stock are validated. `Warehouse::update_by_product_id` only writes `in_stock` and `low_stock_threshold`. ([#98](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/98))
- Page sizes are capped at 200. Customer pages are ordered newest first.
- Minimum Rust version is 1.95.

### Added
- `Coupons::redeem`, the limits `MAX_ITEM_QUANTITY`, `MAX_PAGE_SIZE`, `MIN_PASSWORD_LENGTH`, `MAX_PASSWORD_LENGTH`.
- `LICENSE`, `SECURITY.md`. ([#118](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/118))
- `DatabaseSelector::with_tls_config`, the `rustls` re-export, support for `sslmode=verify-ca` / `verify-full` and `sslrootcert` in pooled connections.

### Migrations
- `2026-12-27-000000_warehouse_stock_checks`: `in_stock >= 0` and `reserved >= 0`, added as `NOT VALID` so existing inconsistent rows do not block the upgrade.
- `2026-12-31-000000_integrity_and_indexes`: indexes, check constraints (`NOT VALID`), one basket position per product (the newest duplicate wins), lower-case e-mail addresses and upper-case coupon codes. ([#50](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/50))

### Upgrading: duplicate accounts and coupon codes
The migration stops if two customers or coupons differ only in case or surrounding spaces; the tenant is not usable until that is resolved. Check every tenant database before upgrading:

```sql
SELECT lower(btrim(email)), count(*) FROM customers GROUP BY 1 HAVING count(*) > 1;
SELECT upper(btrim(code)), count(*) FROM coupons GROUP BY 1 HAVING count(*) > 1;
```

Rows that violate one of the new check constraints stay readable but cannot be updated until they are corrected.

### Upgrading: correct stock of already shipped orders
Orders shipped with earlier versions never reduced `in_stock`. Check the result against a stock count, then run once per tenant database, **before** new orders are shipped with 0.8.0. It also corrects shipments you have since adjusted by hand, so skip those products.

```sql
UPDATE warehouse w SET in_stock = GREATEST(w.in_stock - s.quantity, 0)
FROM (SELECT i.product_id, SUM(i.quantity) AS quantity
      FROM order_items i JOIN orders o ON o.id = i.order_id
      WHERE o.status IN ('Shipping', 'Done')
      GROUP BY i.product_id) s
WHERE w.product_id = s.product_id;
```

## [0.7.0]

### Changed (breaking)
- Removed the process-wide `DATABASE_SELECTOR` singleton. `Shopster` now owns its `DatabaseSelector` (behind an `Arc`) and hands every domain handler a `TenantDb` handle, so multiple `Shopster` instances (e.g. different Tenet backends, isolated tests) can coexist in one process. A second `Shopster::new` no longer silently reuses the first instance's tenants. ([#39](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/39))
- `Baskets::new`, `Orders::new`, ... now take a `TenantDb` instead of a tenant `Uuid`; prefer the `Shopster::baskets(tenant_id)` etc. accessors. `ShopsterError::NotInitialized` is no longer produced.

### Added
- `Shopster::from_shared(Arc<DatabaseSelector>)` and the public `TenantDb` type.

### Dependencies
- `cargo update` to the latest semver-compatible versions; `aes-gcm` 0.10 -> 0.11.

## [0.6.0]

### Security
- `.env` is no longer tracked and is git-ignored; `.env.example` documents the variables. ([#33](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/33))
- Tenant connection strings are no longer logged with their password (`redact_connection_string`). ([#34](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/34))
- `DatabaseHelper` parses connection strings properly, validates database names (`[A-Za-z0-9_-]`, max 63) before using them in `CREATE`/`DROP DATABASE`, returns errors instead of panicking, and `is_database_exists` now distinguishes a missing database from an unreachable server or bad credentials. ([#35](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/35))
- Passwords are hashed with **Argon2id** (19 MiB, t=2, p=1) instead of the legacy Argon2i defaults. Old hashes keep verifying and are rehashed on successful login. Unknown e-mail and wrong password now both return `AuthenticationError` (previously the unknown e-mail returned a `DatabaseError`) and take comparable time. ([#37](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/37))
- Secret settings (`stripe_secret_api_key`, `stripe_webhook_secret`, `sendgrid_api_key`) are encrypted at rest (AES-256-GCM, key supplied via `DatabaseSelector::with_secret_key`). New `Settings::get_secret`, `set_secret`, `encrypt_legacy_secrets`. ([#38](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/38))

### Changed (breaking)
- `Settings::get_all` no longer returns secret settings; `Setting` gained `is_secret` and `value` is empty for secrets; `Settings::update_by_id` refuses secret settings (use `set_secret`).
- A failed `CREATE DATABASE` or migration now makes `DatabaseSelector::get_storage_for_tenant` return `ShopsterError::DatabaseMigrationError` / the underlying error and is retried on the next call, instead of logging a warning and caching a pool for a half-migrated schema. ([#36](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/36))
- Using a handler before `Shopster::new` returns the new `ShopsterError::NotInitialized` instead of panicking. (Partially addresses [#39](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/39); the global `DatabaseSelector` singleton is still in place.)
- `DatabaseHelper::create_database`/`is_database_exists`/`drop_database` return `ShopsterError` results (internal module).
- `simple_logger` moved to dev-dependencies; applications choose their own logger. ([#40](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/40))

### Migrations
- `2026-11-10-060000_settings_secrets` (adds `settings.is_secret`, flags the three secret settings)

## [0.5.0]

### Added
- `OrderStatus::Cancelled` is a new terminal order status representing an order that will never be fulfilled (customer cancellation, stock unavailable, fraud check failure, permanent payment failure, etc). `Orders::is_valid_transition` allows cancellation from any non-terminal status (`New`, `InProgress`, `ReadyToShip`, `Shipping`) into `Cancelled`, and disallows any transition out of `Cancelled` or from `Done`. Cancelling a reserving order releases its warehouse reservation through the same mechanism used for other status transitions. ([#10](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/10))
- `PaymentStatus` enum (`Pending`, `Paid`, `Failed`, `Refunded`) and matching `DbPaymentStatus`, tracked independently of `OrderStatus` since payment and fulfillment are orthogonal (e.g. an order can be `Cancelled` after being `Paid` and still need a refund). `Order` and `DbOrder` gained a `payment_status` field, defaulting to `Pending`. ([#11](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/11))
- `Orders::update_payment_status` updates an order's payment status directly, bypassing fulfillment transition validation — intended for use by payment webhooks (e.g. Stripe) that need to record a payment outcome without driving the fulfillment lifecycle.

### Migrations
- `2026-06-29-020000_order_cancelled_status` (adds the `Cancelled` value to the `dborderstatus` enum; runs outside a transaction, as required by `ALTER TYPE ... ADD VALUE`)
- `2026-06-29-030000_order_payment_status` (adds the `dbpaymentstatus` enum and the `orders.payment_status` column, default `Pending`)

## [0.4.0]

### Added
- `orders::Order` and `DbOrder` now have a `payment_reference` field (nullable, unique) for storing an external payment reference such as a Stripe Checkout Session ID or PaymentIntent ID. ([#7](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/7))
- `Orders::get_by_payment_reference` and `DbOrder::find_by_payment_reference` for looking up an order by its payment reference, enabling webhook idempotency checks.
- `Orders::create_from_basket` now accepts an optional `payment_reference` argument.
- New default-settings migration seeding `stripe_webhook_secret` so every tenant has a row to read/update for verifying Stripe webhook signatures. ([#6](https://github.com/stec-ug-haftungsbeschrankt/shopster/issues/6))

### Migrations
- `2026-06-29-000000_stripe_webhook_secret`
- `2026-06-29-010000_orders_payment_reference`

## [0.3.0] - 2026-06-18

- Async API based on `diesel-async`, additional input validation, password changes separated from profile updates, atomic warehouse updates and checked order transitions.

## [0.2.0] to [0.2.20] - 2025-06-06 to 2026-06-18

- Tenant management through `stec_tenet` from crates.io, order item snapshots, order status handling, warehouse, orders linked to customers, documentation and dependency updates. These patch releases have no individual notes; see the Git history.

## [0.1.0] - 2023-05-30

- Initial version.
