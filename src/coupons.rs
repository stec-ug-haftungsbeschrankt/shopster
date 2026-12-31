//! Discount coupon management.

use crate::TenantDb;
use chrono::NaiveDateTime;

use crate::error::ShopsterError;
use crate::postgresql::dbcoupon::{DbCoupon, InsertableDbCoupon};
use crate::validation::{invalid, validate_currency};
use diesel::result::{DatabaseErrorKind, Error as DieselError};

/// Codes are compared and stored trimmed and in upper case.
fn normalize_code(code: &str) -> String {
    code.trim().to_uppercase()
}

fn validate_rules(coupon: &InsertableDbCoupon) -> Result<(), ShopsterError> {
    if coupon.code.is_empty() {
        return Err(invalid("Coupon code cannot be empty"));
    }
    match (coupon.percent_off, coupon.amount_off) {
        (Some(percent), None) if (0..=100).contains(&percent) => {}
        (Some(_), None) => return Err(invalid("percent_off must be between 0 and 100")),
        (None, Some(amount)) if amount >= 0 => {
            if coupon.currency.is_none() {
                return Err(invalid("A fixed amount needs a currency"));
            }
        }
        (None, Some(_)) => return Err(invalid("amount_off cannot be negative")),
        _ => {
            return Err(invalid(
                "Exactly one of percent_off and amount_off must be set",
            ));
        }
    }
    if let Some(currency) = &coupon.currency {
        validate_currency(currency)?;
    }
    if coupon.max_uses.is_some_and(|max| max <= 0) {
        return Err(invalid("max_uses must be positive"));
    }
    if let (Some(from), Some(until)) = (coupon.valid_from, coupon.valid_until)
        && from > until
    {
        return Err(invalid("valid_from must not be after valid_until"));
    }
    Ok(())
}

/// A discount coupon that can be applied to an order.
#[derive(Debug, Clone, PartialEq)]
pub struct Coupon {
    pub id: i64,
    pub code: String,
    /// Percentage discount (e.g. 10 means 10% off).
    pub percent_off: Option<i32>,
    /// Fixed amount discount in the smallest currency unit (e.g. cents).
    pub amount_off: Option<i64>,
    pub currency: Option<String>,
    pub valid_from: Option<NaiveDateTime>,
    pub valid_until: Option<NaiveDateTime>,
    pub max_uses: Option<i32>,
    pub use_count: i32,
    pub created_at: NaiveDateTime,
}

impl From<DbCoupon> for Coupon {
    fn from(db: DbCoupon) -> Self {
        Coupon {
            id: db.id,
            code: db.code,
            percent_off: db.percent_off,
            amount_off: db.amount_off,
            currency: db.currency,
            valid_from: db.valid_from,
            valid_until: db.valid_until,
            max_uses: db.max_uses,
            use_count: db.use_count,
            created_at: db.created_at,
        }
    }
}

/// Handler for coupon management operations.
pub struct Coupons {
    tenant: TenantDb,
}

impl Coupons {
    pub fn new(tenant: TenantDb) -> Self {
        Coupons { tenant }
    }

    pub async fn get_all(&self) -> Result<Vec<Coupon>, ShopsterError> {
        let db_coupons = DbCoupon::get_all(&self.tenant).await?;
        Ok(db_coupons.into_iter().map(Coupon::from).collect())
    }

    pub async fn find_by_code(&self, code: &str) -> Result<Option<Coupon>, ShopsterError> {
        let coupon = DbCoupon::find_by_code(&self.tenant, &normalize_code(code)).await?;
        Ok(coupon.map(Coupon::from))
    }

    /// Creates a coupon.
    ///
    /// Exactly one of `percent_off` (0 to 100) and `amount_off` (not negative, needs a
    /// `currency`) must be set, `max_uses` must be positive and `valid_from` must not be
    /// after `valid_until`. The code is stored trimmed and in upper case.
    #[allow(clippy::too_many_arguments)] // Grouping them would break the public API.
    pub async fn insert(
        &self,
        code: String,
        percent_off: Option<i32>,
        amount_off: Option<i64>,
        currency: Option<String>,
        valid_from: Option<NaiveDateTime>,
        valid_until: Option<NaiveDateTime>,
        max_uses: Option<i32>,
    ) -> Result<Coupon, ShopsterError> {
        let insertable = InsertableDbCoupon {
            code: normalize_code(&code),
            percent_off,
            amount_off,
            currency,
            valid_from,
            valid_until,
            max_uses,
            use_count: 0,
            created_at: chrono::Utc::now().naive_utc(),
        };
        validate_rules(&insertable)?;
        let db_coupon = DbCoupon::create(&self.tenant, insertable)
            .await
            .map_err(|e| match e {
                ShopsterError::DatabaseError(DieselError::DatabaseError(
                    DatabaseErrorKind::UniqueViolation,
                    _,
                )) => ShopsterError::ConflictError("Coupon code already exists".to_string()),
                other => other,
            })?;
        Ok(Coupon::from(db_coupon))
    }

    /// Validates a coupon code and returns it if currently usable.
    ///
    /// This only reads. Use [`Coupons::redeem`] to actually use the coupon.
    pub async fn validate(&self, code: &str) -> Result<Option<Coupon>, ShopsterError> {
        let Some(coupon) = DbCoupon::find_by_code(&self.tenant, &normalize_code(code)).await?
        else {
            return Ok(None);
        };
        let now = chrono::Utc::now().naive_utc();
        if let Some(valid_from) = coupon.valid_from
            && now < valid_from
        {
            return Ok(None);
        }
        if let Some(valid_until) = coupon.valid_until
            && now > valid_until
        {
            return Ok(None);
        }
        if let Some(max_uses) = coupon.max_uses
            && coupon.use_count >= max_uses
        {
            return Ok(None);
        }
        Ok(Some(Coupon::from(coupon)))
    }

    /// Uses the coupon once. Validity window and `max_uses` are checked in the same
    /// statement that counts the use, so parallel calls can never exceed the limit.
    ///
    /// Returns [`ShopsterError::InvalidOperationError`] if the code is unknown, not yet or
    /// no longer valid, or used up.
    pub async fn redeem(&self, code: &str) -> Result<Coupon, ShopsterError> {
        let db_coupon = DbCoupon::redeem(&self.tenant, &normalize_code(code)).await?;
        db_coupon
            .map(Coupon::from)
            .ok_or_else(|| invalid("Coupon cannot be redeemed"))
    }

    /// Like [`Coupons::redeem`], but by id.
    pub async fn increment_use_count(&self, coupon_id: i64) -> Result<Coupon, ShopsterError> {
        let db_coupon = DbCoupon::increment_use_count(&self.tenant, coupon_id).await?;
        db_coupon
            .map(Coupon::from)
            .ok_or_else(|| invalid("Coupon cannot be redeemed"))
    }

    pub async fn delete(&self, coupon_id: i64) -> Result<bool, ShopsterError> {
        let count = DbCoupon::delete(&self.tenant, coupon_id).await?;
        Ok(count > 0)
    }
}
