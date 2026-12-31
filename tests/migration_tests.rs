//! Schema migrations: rollback and upgrade of existing data. Requires Docker.

mod common;

use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Text};
use diesel_migrations::MigrationHarness;
use stec_shopster::MIGRATIONS;

use crate::common::test_harness;

#[derive(QueryableByName)]
struct Value {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

fn empty_database(url: &str) -> PgConnection {
    let (server, name) = url.rsplit_once('/').unwrap();
    let mut server = PgConnection::establish(server).unwrap();
    sql_query(format!("CREATE DATABASE \"{name}\""))
        .execute(&mut server)
        .unwrap();
    PgConnection::establish(url).unwrap()
}

// #106
#[tokio::test]
async fn all_migrations_can_be_reverted_and_run_again() {
    test_harness(|_, url| async move {
        let mut conn = empty_database(&url);
        let applied = conn.run_pending_migrations(MIGRATIONS).unwrap().len();
        assert_eq!(
            applied,
            conn.revert_all_migrations(MIGRATIONS).unwrap().len()
        );
        assert_eq!(
            applied,
            conn.run_pending_migrations(MIGRATIONS).unwrap().len()
        );
    })
    .await;
}

// #80, #86
#[tokio::test]
async fn upgrade_cleans_existing_data_and_stops_on_duplicate_accounts() {
    test_harness(|_, url| async move {
        let mut conn = empty_database(&url);
        // The state of an installation before the integrity migration.
        for migration in &conn.pending_migrations(MIGRATIONS).unwrap() {
            if migration.name().to_string().starts_with("2026-12-31") {
                break;
            }
            conn.run_migration(migration).unwrap();
        }

        let basket = "00000000-0000-0000-0000-000000000001";
        for statement in [
            "INSERT INTO customers (email, algorithm, password, full_name) VALUES ('A@b.de', 'Argon2', 'x', 'a'), ('a@B.de', 'Argon2', 'x', 'b')".to_string(),
            format!("INSERT INTO baskets (id) VALUES ('{basket}')"),
            format!("INSERT INTO basketproducts (product_id, quantity, basket_id) VALUES (1, 2, '{basket}'), (1, 7, '{basket}')"),
            "INSERT INTO coupons (code, percent_off) VALUES (' welcome ', 250)".to_string(),
        ] {
            sql_query(statement).execute(&mut conn).unwrap();
        }

        let error = conn.run_pending_migrations(MIGRATIONS).unwrap_err().to_string();
        assert!(error.contains("Duplicate customer e-mail"), "{error}");

        sql_query("DELETE FROM customers WHERE full_name = 'b'").execute(&mut conn).unwrap();
        // The invalid coupon does not block the upgrade.
        conn.run_pending_migrations(MIGRATIONS).unwrap();

        let email: Value = sql_query("SELECT email AS value FROM customers").get_result(&mut conn).unwrap();
        assert_eq!("a@b.de", email.value);
        let code: Value = sql_query("SELECT code AS value FROM coupons").get_result(&mut conn).unwrap();
        assert_eq!("WELCOME", code.value);
        let kept: Count = sql_query("SELECT quantity AS count FROM basketproducts").get_result(&mut conn).unwrap();
        assert_eq!(7, kept.count);
    })
    .await;
}
