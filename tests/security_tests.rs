//! Account tokens, reserved secret settings and the pool cache. Requires Docker.

mod common;

use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::Text;
use stec_shopster::customers::{Customer, CustomerProfile};
use stec_shopster::error::ShopsterError;
use stec_shopster::settings::RESERVED_SECRET_TITLES;
use stec_shopster::{DatabaseSelector, PoolSettings, Shopster};
use stec_tenet::password_hash_algorithm::PasswordHashAlgorithm;
use stec_tenet::{Storage, Tenet};
use uuid::Uuid;

use crate::common::test_harness;

async fn new_tenant(tenet: &Tenet, connection_string: String) -> Uuid {
    let tenant = tenet.create_tenant("security".to_string()).await.unwrap();
    let storage = Storage::new_postgresql_database(connection_string, tenant.id);
    tenant.add_storage(&storage).await.unwrap();
    tenant.id
}

fn execute(connection_string: &str, statement: &str) {
    let mut conn = PgConnection::establish(connection_string).unwrap();
    sql_query(statement).execute(&mut conn).unwrap();
}

fn customer(email: &str) -> Customer {
    Customer {
        id: Default::default(),
        email: email.to_string(),
        email_verified: false,
        encryption_mode: PasswordHashAlgorithm::Argon2,
        password: "OriginalPassword1".to_string(),
        full_name: "Token Test".to_string(),
        created_at: Default::default(),
        updated_at: None,
    }
}

fn is_rejected<T>(result: Result<T, ShopsterError>) -> bool {
    matches!(result, Err(ShopsterError::AuthenticationError(_)))
}

// #88
#[tokio::test]
async fn password_reset_needs_a_valid_unused_token() {
    test_harness(|tenet_cs, shopster_cs| async move {
        let tenet = common::tenet(tenet_cs).await;
        let tenant_id = new_tenant(&tenet, shopster_cs.clone()).await;
        let shopster = Shopster::new(DatabaseSelector::new(tenet));
        let customers = shopster.customers(tenant_id).unwrap();
        let id = customers
            .insert(&customer("a@example.com"))
            .await
            .unwrap()
            .id;
        let request = async || {
            customers
                .request_password_reset("A@Example.com".to_string())
                .await
                .unwrap()
                .unwrap()
        };

        let unknown = customers
            .request_password_reset("nobody@example.com".to_string())
            .await
            .unwrap();
        assert_eq!(None, unknown);
        assert!(is_rejected(
            customers.reset_password("guess", "NewPassword12").await
        ));

        // A newer request replaces the older token.
        let first = request().await;
        let second = request().await;
        assert!(is_rejected(
            customers.reset_password(&first, "NewPassword12").await
        ));

        // A rejected password does not use up the token.
        assert!(customers.reset_password(&second, "short").await.is_err());
        // A verification token is no reset token.
        let verification = customers.request_email_verification(id).await.unwrap();
        assert!(is_rejected(
            customers
                .reset_password(&verification, "NewPassword12")
                .await
        ));
        customers
            .reset_password(&second, "NewPassword12")
            .await
            .unwrap();
        assert!(
            customers
                .verify_password(id, "NewPassword12")
                .await
                .unwrap()
        );
        assert!(is_rejected(
            customers.reset_password(&second, "OtherPassword1").await
        ));

        // Expired tokens are rejected.
        let expired = request().await;
        execute(
            &shopster_cs,
            "UPDATE customer_tokens SET expires_at = now() - interval '1 day'",
        );
        assert!(is_rejected(
            customers.reset_password(&expired, "OtherPassword1").await
        ));

        // A password change invalidates a pending reset.
        let pending = request().await;
        customers.set_password(id, "AdminPassword1").await.unwrap();
        assert!(
            customers
                .verify_password(id, "AdminPassword1")
                .await
                .unwrap()
        );
        assert!(is_rejected(
            customers.reset_password(&pending, "OtherPassword1").await
        ));
        assert!(customers.set_password(id, "short").await.is_err());
        assert!(
            customers
                .set_password(Uuid::new_v4(), "AdminPassword1")
                .await
                .is_err()
        );

        // Only the hash is stored.
        let token = request().await;
        let mut conn = PgConnection::establish(&shopster_cs).unwrap();
        #[derive(QueryableByName)]
        struct Stored {
            #[diesel(sql_type = Text)]
            token_hash: String,
        }
        let stored: Vec<Stored> = sql_query("SELECT token_hash FROM customer_tokens")
            .load(&mut conn)
            .unwrap();
        assert!(stored.iter().all(|row| row.token_hash != token));

        // Deleting the customer removes the tokens.
        assert!(customers.remove(id).await.unwrap());
        assert!(is_rejected(
            customers.reset_password(&token, "OtherPassword1").await
        ));
    })
    .await;
}

// #88
#[tokio::test]
async fn email_verification_is_bound_to_the_address() {
    test_harness(|tenet_cs, shopster_cs| async move {
        let tenet = common::tenet(tenet_cs).await;
        let tenant_id = new_tenant(&tenet, shopster_cs).await;
        let shopster = Shopster::new(DatabaseSelector::new(tenet));
        let customers = shopster.customers(tenant_id).unwrap();
        let id = customers
            .insert(&customer("b@example.com"))
            .await
            .unwrap()
            .id;
        let profile = |email: &str| CustomerProfile {
            email: email.to_string(),
            email_verified: false,
            full_name: "Token Test".to_string(),
        };

        assert!(
            customers
                .request_email_verification(Uuid::new_v4())
                .await
                .is_err()
        );
        let outdated = customers.request_email_verification(id).await.unwrap();
        customers
            .update(id, &profile("new@example.com"))
            .await
            .unwrap();
        assert!(is_rejected(customers.verify_email(&outdated).await));

        // An update that keeps the address keeps the token.
        let token = customers.request_email_verification(id).await.unwrap();
        customers
            .update(id, &profile("new@example.com"))
            .await
            .unwrap();
        assert!(customers.verify_email(&token).await.unwrap().email_verified);
        assert!(is_rejected(customers.verify_email(&token).await));
    })
    .await;
}

// #91
#[tokio::test]
async fn reserved_titles_cannot_become_plain_settings() {
    test_harness(|tenet_cs, shopster_cs| async move {
        let tenet = common::tenet(tenet_cs).await;
        let tenant_id = new_tenant(&tenet, shopster_cs).await;
        let shopster = Shopster::new(DatabaseSelector::new(tenet));
        let settings = shopster.settings(tenant_id).unwrap();

        for title in RESERVED_SECRET_TITLES {
            settings.delete_by_title(title.to_string()).await.unwrap();
            for attempt in [title.to_string(), format!(" {} ", title.to_uppercase())] {
                let result = settings
                    .insert(attempt, "String".to_string(), "sk_live_x".to_string())
                    .await;
                assert!(matches!(
                    result,
                    Err(ShopsterError::InvalidOperationError(_))
                ));
            }
        }
        let all = settings.get_all().await.unwrap();
        assert!(all.iter().all(|s| s.value != "sk_live_x"));
    })
    .await;
}

// #92
#[tokio::test]
async fn failed_lookups_leave_no_cache_entry_and_entries_can_be_invalidated() {
    test_harness(|tenet_cs, shopster_cs| async move {
        let tenet = common::tenet(tenet_cs).await;
        let tenant_id = new_tenant(&tenet, shopster_cs).await;
        let selector = DatabaseSelector::new(tenet);

        for _ in 0..3 {
            let result = selector.get_storage_for_tenant(Uuid::new_v4()).await;
            assert!(matches!(result, Err(ShopsterError::TenantNotFoundError)));
        }
        assert_eq!(0, selector.cached_tenants().await);

        selector.get_storage_for_tenant(tenant_id).await.unwrap();
        assert_eq!(1, selector.cached_tenants().await);
        assert!(selector.invalidate(tenant_id).await);
        assert!(!selector.invalidate(tenant_id).await);
        assert_eq!(0, selector.cached_tenants().await);
        selector.get_storage_for_tenant(tenant_id).await.unwrap();
    })
    .await;
}

// #92
#[tokio::test]
async fn pool_settings_are_applied_and_checked() {
    test_harness(|tenet_cs, shopster_cs| async move {
        let tenet = common::tenet(tenet_cs.clone()).await;
        let tenant_id = new_tenant(&tenet, shopster_cs.clone()).await;

        let settings = PoolSettings {
            max_size: 2,
            ..PoolSettings::default()
        };
        let selector = DatabaseSelector::new(tenet).with_pool_settings(settings);
        let pool = selector.get_storage_for_tenant(tenant_id).await.unwrap();
        let _first = pool.get().await.unwrap();
        let _second = pool.get().await.unwrap();
        assert_eq!(2, pool.state().connections);

        let invalid = PoolSettings {
            max_size: 0,
            ..PoolSettings::default()
        };
        let selector =
            DatabaseSelector::new(common::tenet(tenet_cs).await).with_pool_settings(invalid);
        let result = selector.add_default(shopster_cs).await;
        assert!(matches!(
            result,
            Err(ShopsterError::InvalidOperationError(_))
        ));
    })
    .await;
}

// #105
#[tokio::test]
async fn default_database_is_created_under_a_stable_id() {
    test_harness(|tenet_cs, shopster_cs| async move {
        let tenant_id = Uuid::new_v4();
        // The database does not exist yet, and a restart finds it again.
        for _ in 0..2 {
            let tenet = common::tenet(tenet_cs.clone()).await;
            let selector = DatabaseSelector::new(tenet);
            selector
                .add_default_with_id(tenant_id, shopster_cs.clone())
                .await
                .unwrap();
            let shopster = Shopster::new(selector);
            let settings = shopster.settings(tenant_id).unwrap();
            assert!(!settings.get_all().await.unwrap().is_empty());
        }
    })
    .await;
}
