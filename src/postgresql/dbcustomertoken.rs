//! One-time tokens for password reset and e-mail verification. Only hashes are stored.

use crate::ShopsterError;
use crate::TenantDb;
use crate::postgresql::dbcustomer::DbCustomer;
use crate::schema::{customer_tokens, customers};
use chrono::{Duration, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenPurpose {
    PasswordReset,
    EmailVerification,
}

impl TokenPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            TokenPurpose::PasswordReset => "password_reset",
            TokenPurpose::EmailVerification => "email_verification",
        }
    }
}

/// The tokens have 256 random bits, so a fast unsalted hash is sufficient.
fn hash_token(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn new_token() -> String {
    let bytes: [u8; 32] = rand::random();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Marks a valid token as used and returns its owner. The single `UPDATE` makes sure that
/// only one of several concurrent calls succeeds.
async fn consume(
    conn: &mut AsyncPgConnection,
    token: &str,
    purpose: TokenPurpose,
) -> Result<Uuid, ShopsterError> {
    let now = Utc::now().naive_utc();
    diesel::update(
        customer_tokens::table
            .filter(customer_tokens::token_hash.eq(hash_token(token)))
            .filter(customer_tokens::purpose.eq(purpose.as_str()))
            .filter(customer_tokens::used_at.is_null())
            .filter(customer_tokens::expires_at.gt(now)),
    )
    .set(customer_tokens::used_at.eq(Some(now)))
    .returning(customer_tokens::customer_id)
    .get_result(conn)
    .await
    .optional()?
    .ok_or_else(|| ShopsterError::AuthenticationError("Invalid or expired token".to_string()))
}

pub struct DbCustomerToken;

impl DbCustomerToken {
    /// Stores a new token and removes the earlier ones with the same purpose.
    pub async fn issue(
        tenant: &TenantDb,
        customer_id: Uuid,
        purpose: TokenPurpose,
        validity: Duration,
    ) -> Result<String, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let token = new_token();
        let token_hash = hash_token(&token);
        conn.transaction(async |conn| {
            // Serializes concurrent requests, so that only one token stays valid.
            customers::table
                .filter(customers::id.eq(customer_id))
                .select(customers::id)
                .for_update()
                .first::<Uuid>(conn)
                .await?;
            diesel::delete(
                customer_tokens::table
                    .filter(customer_tokens::customer_id.eq(customer_id))
                    .filter(customer_tokens::purpose.eq(purpose.as_str())),
            )
            .execute(conn)
            .await?;
            diesel::insert_into(customer_tokens::table)
                .values((
                    customer_tokens::token_hash.eq(token_hash),
                    customer_tokens::customer_id.eq(customer_id),
                    customer_tokens::purpose.eq(purpose.as_str()),
                    customer_tokens::expires_at.eq(Utc::now().naive_utc() + validity),
                ))
                .execute(conn)
                .await?;
            Ok::<_, ShopsterError>(())
        })
        .await?;
        Ok(token)
    }

    pub async fn reset_password(
        tenant: &TenantDb,
        token: &str,
        password_hash: &str,
        algorithm: &str,
    ) -> Result<(), ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        conn.transaction(async |conn| {
            let customer_id = consume(conn, token, TokenPurpose::PasswordReset).await?;
            diesel::update(customers::table.filter(customers::id.eq(customer_id)))
                .set((
                    customers::password.eq(password_hash),
                    customers::algorithm.eq(algorithm),
                    customers::updated_at.eq(Some(Utc::now().naive_utc())),
                ))
                .execute(conn)
                .await?;
            Ok(())
        })
        .await
    }

    pub async fn verify_email(tenant: &TenantDb, token: &str) -> Result<DbCustomer, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        conn.transaction(async |conn| {
            let customer_id = consume(conn, token, TokenPurpose::EmailVerification).await?;
            let customer = diesel::update(customers::table.filter(customers::id.eq(customer_id)))
                .set((
                    customers::email_verified.eq(true),
                    customers::updated_at.eq(Some(Utc::now().naive_utc())),
                ))
                .get_result(conn)
                .await?;
            Ok(customer)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_and_only_their_hash_is_comparable() {
        let token = new_token();
        assert_eq!(64, token.len());
        assert_ne!(token, new_token());
        assert_eq!(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            hash_token("abc")
        );
    }
}
