//! Customer management and authentication.

use crate::TenantDb;
use std::convert::TryFrom;
use std::str::FromStr;

use crate::error::ShopsterError;
use crate::postgresql::dbcustomer::{
    DbCustomer, DbCustomerMessage, DbProfileMessage, dummy_verify, hash_password_argon2id,
};
use crate::postgresql::dbcustomertoken::{DbCustomerToken, TokenPurpose};
use crate::validation::{invalid, is_valid_email, normalize_email, validate_password};
use chrono::{Duration, NaiveDateTime, Utc};
use diesel::result::{DatabaseErrorKind, Error as DieselError};
use log::warn;
use stec_tenet::password_hash_algorithm::PasswordHashAlgorithm;
use uuid::Uuid;

/// How long a password reset token is valid.
pub const PASSWORD_RESET_VALIDITY: Duration = Duration::hours(1);
/// How long an e-mail verification token is valid.
pub const EMAIL_VERIFICATION_VALIDITY: Duration = Duration::hours(48);

/// Name under which new password hashes are stored.
const ALGORITHM: &str = "Argon2";

/// A customer in the shop system.
#[derive(Clone)]
pub struct Customer {
    pub id: Uuid,
    pub email: String,
    pub email_verified: bool,
    pub encryption_mode: PasswordHashAlgorithm,
    pub password: String,
    pub full_name: String,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
}

/// Profile fields that can be changed via `Customers::update()`.
/// Password is intentionally absent — use `change_password` or `reset_password`.
pub struct CustomerProfile {
    pub email: String,
    pub email_verified: bool,
    pub full_name: String,
}

impl TryFrom<&DbCustomer> for Customer {
    type Error = ShopsterError;

    fn try_from(db_customer: &DbCustomer) -> Result<Self, Self::Error> {
        Ok(Customer {
            id: db_customer.id,
            email: db_customer.email.clone(),
            email_verified: db_customer.email_verified,
            encryption_mode: PasswordHashAlgorithm::from_str(&db_customer.algorithm).map_err(
                |_| {
                    ShopsterError::InvalidOperationError(format!(
                        "Invalid encryption mode: {}",
                        db_customer.algorithm
                    ))
                },
            )?,
            password: db_customer.password.clone(),
            full_name: db_customer.full_name.clone(),
            created_at: db_customer.created_at,
            updated_at: db_customer.updated_at,
        })
    }
}

impl From<&Customer> for DbCustomer {
    fn from(customer: &Customer) -> Self {
        DbCustomer {
            id: customer.id,
            email: customer.email.clone(),
            email_verified: customer.email_verified,
            algorithm: customer.encryption_mode.to_string(),
            password: customer.password.clone(),
            full_name: customer.full_name.clone(),
            created_at: Utc::now().naive_utc(),
            updated_at: Some(Utc::now().naive_utc()),
        }
    }
}

impl From<&Customer> for DbCustomerMessage {
    fn from(customer: &Customer) -> Self {
        DbCustomerMessage {
            email: customer.email.clone(),
            email_verified: customer.email_verified,
            algorithm: customer.encryption_mode.to_string(),
            password: customer.password.clone(),
            full_name: customer.full_name.clone(),
        }
    }
}

impl From<&CustomerProfile> for DbProfileMessage {
    fn from(profile: &CustomerProfile) -> Self {
        DbProfileMessage {
            email: profile.email.clone(),
            email_verified: profile.email_verified,
            full_name: profile.full_name.clone(),
        }
    }
}

/// Handler for customer management operations.
pub struct Customers {
    tenant: TenantDb,
}

impl Customers {
    pub fn new(tenant: TenantDb) -> Self {
        Customers { tenant }
    }

    pub async fn get_all(&self) -> Result<Vec<Customer>, ShopsterError> {
        let db_customers = DbCustomer::get_all(&self.tenant).await?;
        let customers = db_customers
            .iter()
            .map(Customer::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(customers)
    }

    pub async fn get(&self, customer_id: Uuid) -> Result<Customer, ShopsterError> {
        let db_customer = DbCustomer::find(&self.tenant, customer_id).await?;
        let customer = Customer::try_from(&db_customer)?;
        Ok(customer)
    }

    /// Looks a customer up by e-mail address, ignoring case and surrounding spaces.
    pub async fn find_by_email(&self, email: String) -> Result<Customer, ShopsterError> {
        let db_customer = DbCustomer::find_by_email(&self.tenant, normalize_email(&email)).await?;
        let customer = Customer::try_from(&db_customer)?;
        Ok(customer)
    }

    /// Creates a customer. `customer.password` is the plain text password, which must be
    /// [`MIN_PASSWORD_LENGTH`](crate::MIN_PASSWORD_LENGTH) to
    /// [`MAX_PASSWORD_LENGTH`](crate::MAX_PASSWORD_LENGTH) characters long.
    ///
    /// The e-mail address is stored trimmed and in lower case. A second account with the
    /// same address returns [`ShopsterError::ConflictError`].
    pub async fn insert(&self, customer: &Customer) -> Result<Customer, ShopsterError> {
        let mut db_customer = DbCustomerMessage::from(customer);
        db_customer.email = normalize_email(&db_customer.email);
        if !is_valid_email(&db_customer.email) {
            return Err(invalid("Invalid email format"));
        }
        validate_password(&db_customer.password)?;
        let created_customer = DbCustomer::create(&self.tenant, db_customer)
            .await
            .map_err(map_email_unique_violation)?;

        let reply = Customer::try_from(&created_customer)?;
        Ok(reply)
    }

    pub async fn update(
        &self,
        customer_id: Uuid,
        profile: &CustomerProfile,
    ) -> Result<Customer, ShopsterError> {
        let mut db_profile = DbProfileMessage::from(profile);
        db_profile.email = normalize_email(&db_profile.email);
        if !is_valid_email(&db_profile.email) {
            return Err(invalid("Invalid email format"));
        }
        let updated_customer = DbCustomer::update(&self.tenant, customer_id, db_profile)
            .await
            .map_err(map_email_unique_violation)?;
        Customer::try_from(&updated_customer)
    }

    pub async fn remove(&self, customer_id: Uuid) -> Result<bool, ShopsterError> {
        let result = DbCustomer::delete(&self.tenant, customer_id).await?;
        Ok(result > 0)
    }

    pub async fn verify_password(
        &self,
        customer_id: Uuid,
        password: &str,
    ) -> Result<bool, ShopsterError> {
        let db_customer = DbCustomer::find(&self.tenant, customer_id).await?;
        db_customer.verify_password(password)
    }

    pub async fn verify_email_password(
        &self,
        email: String,
        password: &str,
    ) -> Result<Customer, ShopsterError> {
        let db_customer =
            match DbCustomer::find_by_email(&self.tenant, normalize_email(&email)).await {
                Ok(customer) => customer,
                Err(ShopsterError::DatabaseError(diesel::result::Error::NotFound)) => {
                    // Unknown e-mail: do the same expensive work and return the same error as
                    // for a wrong password, so neither the response nor its timing reveals
                    // whether an account exists.
                    dummy_verify(password);
                    return Err(ShopsterError::AuthenticationError(
                        "Ungültiges Passwort".to_string(),
                    ));
                }
                Err(e) => return Err(e),
            };

        let is_valid = db_customer.verify_password(password)?;

        if !is_valid {
            return Err(ShopsterError::AuthenticationError(
                "Ungültiges Passwort".to_string(),
            ));
        }

        // Transparently upgrade hashes made with an older/weaker policy. A failure here
        // must not fail an otherwise successful login.
        if db_customer.password_needs_rehash() {
            match hash_password_argon2id(password) {
                Ok(new_hash) => {
                    if let Err(e) = DbCustomer::update_password(
                        &self.tenant,
                        db_customer.id,
                        &new_hash,
                        &db_customer.algorithm,
                    )
                    .await
                    {
                        warn!(
                            "Could not store upgraded password hash for customer {}: {:?}",
                            db_customer.id, e
                        );
                    }
                }
                Err(e) => warn!(
                    "Could not rehash password for customer {}: {:?}",
                    db_customer.id, e
                ),
            }
        }

        let customer = Customer::try_from(&db_customer)?;
        Ok(customer)
    }

    pub async fn change_password(
        &self,
        customer_id: Uuid,
        current_password: &str,
        new_password: &str,
    ) -> Result<bool, ShopsterError> {
        let mut db_customer = DbCustomer::find(&self.tenant, customer_id).await?;

        let is_valid = db_customer.verify_password(current_password)?;

        if !is_valid {
            return Err(ShopsterError::AuthenticationError(
                "Aktuelles Passwort ist ungültig".to_string(),
            ));
        }

        validate_password(new_password)?;
        db_customer.password = new_password.to_string();
        db_customer.hash_password()?;

        DbCustomer::update_password(
            &self.tenant,
            customer_id,
            &db_customer.password,
            &db_customer.algorithm,
        )
        .await?;

        Ok(true)
    }

    /// Sets a new password without any proof, for administrators. Self-service flows must
    /// use [`request_password_reset`](Self::request_password_reset) and
    /// [`reset_password`](Self::reset_password).
    pub async fn set_password(
        &self,
        customer_id: Uuid,
        new_password: &str,
    ) -> Result<(), ShopsterError> {
        validate_password(new_password)?;
        DbCustomer::find(&self.tenant, customer_id).await?;
        let hash = hash_password_argon2id(new_password)?;
        DbCustomer::update_password(&self.tenant, customer_id, &hash, ALGORITHM).await
    }

    /// Issues a password reset token that is valid once for [`PASSWORD_RESET_VALIDITY`].
    /// The host sends it to the customer's e-mail address; only a hash of it is stored.
    /// Earlier reset tokens of the customer become invalid.
    ///
    /// Returns `None` for an unknown address. Show the user the same answer in both cases,
    /// so that it cannot be found out who has an account.
    pub async fn request_password_reset(
        &self,
        email: String,
    ) -> Result<Option<String>, ShopsterError> {
        match DbCustomer::find_by_email(&self.tenant, normalize_email(&email)).await {
            Ok(customer) => DbCustomerToken::issue(
                &self.tenant,
                customer.id,
                TokenPurpose::PasswordReset,
                PASSWORD_RESET_VALIDITY,
            )
            .await
            .map(Some),
            Err(ShopsterError::DatabaseError(DieselError::NotFound)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Sets a new password for the owner of a reset token and uses up the token.
    ///
    /// An unknown, expired or already used token returns
    /// [`ShopsterError::AuthenticationError`].
    pub async fn reset_password(
        &self,
        token: &str,
        new_password: &str,
    ) -> Result<(), ShopsterError> {
        validate_password(new_password)?;
        let hash = hash_password_argon2id(new_password)?;
        DbCustomerToken::reset_password(&self.tenant, token, &hash, ALGORITHM).await
    }

    /// Issues a token that confirms the customer's current e-mail address, valid once for
    /// [`EMAIL_VERIFICATION_VALIDITY`]. Changing the address invalidates it.
    pub async fn request_email_verification(
        &self,
        customer_id: Uuid,
    ) -> Result<String, ShopsterError> {
        DbCustomer::find(&self.tenant, customer_id).await?;
        DbCustomerToken::issue(
            &self.tenant,
            customer_id,
            TokenPurpose::EmailVerification,
            EMAIL_VERIFICATION_VALIDITY,
        )
        .await
    }

    /// Marks the e-mail address as verified for the owner of a verification token.
    pub async fn verify_email(&self, token: &str) -> Result<Customer, ShopsterError> {
        let db_customer = DbCustomerToken::verify_email(&self.tenant, token).await?;
        Customer::try_from(&db_customer)
    }

    pub async fn count_customers(&self) -> Result<i64, ShopsterError> {
        let count = DbCustomer::count(&self.tenant).await?;
        Ok(count)
    }

    /// Case-insensitive substring search in e-mail address and name. `%` and `_` in the
    /// search term are matched literally.
    pub async fn search_customers(
        &self,
        search_term: &str,
    ) -> Result<Vec<Customer>, ShopsterError> {
        let db_customers = DbCustomer::search(&self.tenant, search_term).await?;
        let customers = db_customers
            .iter()
            .map(Customer::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(customers)
    }

    /// Returns one page of customers, newest first. Pages start at 1 (smaller values are
    /// treated as 1); `per_page` is capped at [`MAX_PAGE_SIZE`](crate::MAX_PAGE_SIZE) and
    /// defaults to 50 if it is zero or less.
    pub async fn get_customers_with_pagination(
        &self,
        page: i64,
        per_page: i64,
    ) -> Result<Vec<Customer>, ShopsterError> {
        let db_customers = DbCustomer::get_with_pagination(&self.tenant, page, per_page).await?;
        let customers = db_customers
            .iter()
            .map(Customer::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(customers)
    }
}

fn map_email_unique_violation(e: ShopsterError) -> ShopsterError {
    match e {
        ShopsterError::DatabaseError(DieselError::DatabaseError(
            DatabaseErrorKind::UniqueViolation,
            _,
        )) => ShopsterError::ConflictError("E-mail address already exists".to_string()),
        other => other,
    }
}
