use chrono::NaiveDateTime;
use diesel::deserialize::{self, FromSql, FromSqlRow};
use diesel::expression::AsExpression;
use diesel::pg::{Pg, PgValue};
use diesel::prelude::*;
use diesel::serialize::{self, IsNull, Output, ToSql};
use diesel::{self, Insertable, Queryable};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use std::convert::TryFrom;
use std::fmt;
use std::io::Write;
use uuid::Uuid;

use crate::ShopsterError;
use crate::TenantDb;
use crate::schema::*;

#[derive(
    Debug, AsExpression, FromSqlRow, Serialize, Deserialize, PartialEq, PartialOrd, Copy, Clone,
)]
#[diesel(sql_type = crate::schema::sql_types::DbOrderStatus)]
pub enum DbOrderStatus {
    New,
    InProgress,
    ReadyToShip,
    Shipping,
    Done,
    Cancelled,
}

impl fmt::Display for DbOrderStatus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl ToSql<crate::schema::sql_types::DbOrderStatus, Pg> for DbOrderStatus {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        match *self {
            DbOrderStatus::New => out.write_all(b"New")?,
            DbOrderStatus::InProgress => out.write_all(b"InProgress")?,
            DbOrderStatus::ReadyToShip => out.write_all(b"ReadyToShip")?,
            DbOrderStatus::Shipping => out.write_all(b"Shipping")?,
            DbOrderStatus::Done => out.write_all(b"Done")?,
            DbOrderStatus::Cancelled => out.write_all(b"Cancelled")?,
        }
        Ok(IsNull::No)
    }
}

impl FromSql<crate::schema::sql_types::DbOrderStatus, Pg> for DbOrderStatus {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        match bytes.as_bytes() {
            b"New" => Ok(DbOrderStatus::New),
            b"InProgress" => Ok(DbOrderStatus::InProgress),
            b"ReadyToShip" => Ok(DbOrderStatus::ReadyToShip),
            b"Shipping" => Ok(DbOrderStatus::Shipping),
            b"Done" => Ok(DbOrderStatus::Done),
            b"Cancelled" => Ok(DbOrderStatus::Cancelled),
            _ => Err("Unrecognized enum variant".into()),
        }
    }
}

impl From<&DbOrderStatus> for i32 {
    fn from(status: &DbOrderStatus) -> Self {
        match status {
            DbOrderStatus::New => 0,
            DbOrderStatus::InProgress => 1,
            DbOrderStatus::ReadyToShip => 2,
            DbOrderStatus::Shipping => 3,
            DbOrderStatus::Done => 4,
            DbOrderStatus::Cancelled => 5,
        }
    }
}

impl TryFrom<i32> for DbOrderStatus {
    type Error = String;

    fn try_from(status: i32) -> Result<Self, Self::Error> {
        match status {
            0 => Ok(DbOrderStatus::New),
            1 => Ok(DbOrderStatus::InProgress),
            2 => Ok(DbOrderStatus::ReadyToShip),
            3 => Ok(DbOrderStatus::Shipping),
            4 => Ok(DbOrderStatus::Done),
            5 => Ok(DbOrderStatus::Cancelled),
            _ => Err(format!("Unknown order status: {}", status)),
        }
    }
}

#[derive(
    Debug, AsExpression, FromSqlRow, Serialize, Deserialize, PartialEq, PartialOrd, Copy, Clone,
)]
#[diesel(sql_type = crate::schema::sql_types::DbPaymentStatus)]
pub enum DbPaymentStatus {
    Pending,
    Paid,
    Failed,
    Refunded,
}

impl fmt::Display for DbPaymentStatus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl ToSql<crate::schema::sql_types::DbPaymentStatus, Pg> for DbPaymentStatus {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        match *self {
            DbPaymentStatus::Pending => out.write_all(b"Pending")?,
            DbPaymentStatus::Paid => out.write_all(b"Paid")?,
            DbPaymentStatus::Failed => out.write_all(b"Failed")?,
            DbPaymentStatus::Refunded => out.write_all(b"Refunded")?,
        }
        Ok(IsNull::No)
    }
}

impl FromSql<crate::schema::sql_types::DbPaymentStatus, Pg> for DbPaymentStatus {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        match bytes.as_bytes() {
            b"Pending" => Ok(DbPaymentStatus::Pending),
            b"Paid" => Ok(DbPaymentStatus::Paid),
            b"Failed" => Ok(DbPaymentStatus::Failed),
            b"Refunded" => Ok(DbPaymentStatus::Refunded),
            _ => Err("Unrecognized enum variant".into()),
        }
    }
}

impl From<&DbPaymentStatus> for i32 {
    fn from(status: &DbPaymentStatus) -> Self {
        match status {
            DbPaymentStatus::Pending => 0,
            DbPaymentStatus::Paid => 1,
            DbPaymentStatus::Failed => 2,
            DbPaymentStatus::Refunded => 3,
        }
    }
}

impl TryFrom<i32> for DbPaymentStatus {
    type Error = String;

    fn try_from(status: i32) -> Result<Self, Self::Error> {
        match status {
            0 => Ok(DbPaymentStatus::Pending),
            1 => Ok(DbPaymentStatus::Paid),
            2 => Ok(DbPaymentStatus::Failed),
            3 => Ok(DbPaymentStatus::Refunded),
            _ => Err(format!("Unknown payment status: {}", status)),
        }
    }
}

#[derive(
    Debug, Serialize, Deserialize, Identifiable, PartialEq, Queryable, Insertable, AsChangeset,
)]
#[diesel(table_name = orders)]
pub struct DbOrder {
    pub id: i64,
    pub customer_id: Option<Uuid>,
    pub status: DbOrderStatus,
    pub delivery_address: String,
    pub billing_address: String,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub payment_reference: Option<String>,
    pub payment_status: DbPaymentStatus,
    pub coupon_code: Option<String>,
    pub discount_amount: Option<i64>,
    pub charged_total: Option<i64>,
    pub contact_email: Option<String>,
    pub contact_name: Option<String>,
}

/// The columns [`crate::orders::Orders::update`] may change. Payment and discount fields
/// and `created_at` are deliberately absent, so a stale `Order` cannot overwrite them.
#[derive(Debug, AsChangeset)]
#[diesel(table_name = orders)]
pub struct DbOrderChangeset {
    pub customer_id: Option<Uuid>,
    pub status: DbOrderStatus,
    pub delivery_address: String,
    pub billing_address: String,
    pub updated_at: Option<NaiveDateTime>,
    pub contact_email: Option<String>,
    pub contact_name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Insertable)]
#[diesel(table_name = orders)]
pub struct InsertableDbOrder {
    pub customer_id: Option<Uuid>,
    pub status: DbOrderStatus,
    pub delivery_address: String,
    pub billing_address: String,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub payment_reference: Option<String>,
    pub payment_status: DbPaymentStatus,
    pub coupon_code: Option<String>,
    pub discount_amount: Option<i64>,
    pub charged_total: Option<i64>,
    pub contact_email: Option<String>,
    pub contact_name: Option<String>,
}

impl From<&DbOrder> for InsertableDbOrder {
    fn from(order: &DbOrder) -> Self {
        InsertableDbOrder {
            customer_id: order.customer_id,
            status: order.status,
            delivery_address: order.delivery_address.clone(),
            billing_address: order.billing_address.clone(),
            created_at: order.created_at,
            updated_at: order.updated_at,
            payment_reference: order.payment_reference.clone(),
            payment_status: order.payment_status,
            coupon_code: order.coupon_code.clone(),
            discount_amount: order.discount_amount,
            charged_total: order.charged_total,
            contact_email: order.contact_email.clone(),
            contact_name: order.contact_name.clone(),
        }
    }
}

#[derive(
    Debug, Serialize, Deserialize, Identifiable, PartialEq, Queryable, Insertable, AsChangeset,
)]
#[diesel(table_name = order_items)]
pub struct DbOrderItem {
    pub id: i64,
    pub order_id: i64,
    pub product_id: i64,
    pub quantity: i64,
    pub article_number: String,
    pub gtin: String,
    pub title: String,
    pub short_description: String,
    pub description: String,
    pub tags: String,
    pub title_image: String,
    pub additional_images: String,
    pub price: i64,
    pub currency: String,
    pub weight: i32,
    pub created_at: NaiveDateTime,
}

#[derive(Debug, Serialize, Deserialize, Insertable)]
#[diesel(table_name = order_items)]
pub struct InsertableDbOrderItem {
    pub order_id: i64,
    pub product_id: i64,
    pub quantity: i64,
    pub article_number: String,
    pub gtin: String,
    pub title: String,
    pub short_description: String,
    pub description: String,
    pub tags: String,
    pub title_image: String,
    pub additional_images: String,
    pub price: i64,
    pub currency: String,
    pub weight: i32,
    pub created_at: NaiveDateTime,
}

impl From<&DbOrderItem> for InsertableDbOrderItem {
    fn from(item: &DbOrderItem) -> Self {
        InsertableDbOrderItem {
            order_id: item.order_id,
            product_id: item.product_id,
            quantity: item.quantity,
            article_number: item.article_number.clone(),
            gtin: item.gtin.clone(),
            title: item.title.clone(),
            short_description: item.short_description.clone(),
            description: item.description.clone(),
            tags: item.tags.clone(),
            title_image: item.title_image.clone(),
            additional_images: item.additional_images.clone(),
            price: item.price,
            currency: item.currency.clone(),
            weight: item.weight,
            created_at: item.created_at,
        }
    }
}

impl DbOrderItem {
    pub async fn get_for_order(
        tenant: &TenantDb,
        order_id: i64,
    ) -> Result<Vec<Self>, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;
        Self::get_for_order_conn(&mut conn, order_id).await
    }

    pub async fn get_for_order_conn(
        conn: &mut AsyncPgConnection,
        order_id: i64,
    ) -> Result<Vec<Self>, ShopsterError> {
        let items = order_items::table
            .filter(order_items::order_id.eq(order_id))
            .get_results(conn)
            .await?;
        Ok(items)
    }

    pub async fn create_for_order(
        tenant: &TenantDb,
        items: Vec<DbOrderItem>,
    ) -> Result<Vec<Self>, ShopsterError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;
        let insertables: Vec<InsertableDbOrderItem> =
            items.iter().map(InsertableDbOrderItem::from).collect();
        let db_items = diesel::insert_into(order_items::table)
            .values(insertables)
            .get_results(&mut conn)
            .await?;
        Ok(db_items)
    }

    pub async fn create_for_order_conn(
        conn: &mut AsyncPgConnection,
        items: Vec<DbOrderItem>,
    ) -> Result<Vec<Self>, ShopsterError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        let insertables: Vec<InsertableDbOrderItem> =
            items.iter().map(InsertableDbOrderItem::from).collect();
        let db_items = diesel::insert_into(order_items::table)
            .values(insertables)
            .get_results(conn)
            .await?;
        Ok(db_items)
    }
}

impl DbOrder {
    pub async fn list(
        tenant: &TenantDb,
        status: Option<DbOrderStatus>,
        payment_status: Option<DbPaymentStatus>,
        customer_id: Option<Uuid>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Self>, i64), ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        // We build the filtered query using Diesel's boxed queries for composability.
        let mut base = orders::table.into_boxed();
        if let Some(s) = status {
            base = base.filter(orders::status.eq(s));
        }
        if let Some(ps) = payment_status {
            base = base.filter(orders::payment_status.eq(ps));
        }
        if let Some(cid) = customer_id {
            base = base.filter(orders::customer_id.eq(cid));
        }

        let total: i64 = {
            let mut count_query = orders::table.into_boxed();
            if let Some(s) = status {
                count_query = count_query.filter(orders::status.eq(s));
            }
            if let Some(ps) = payment_status {
                count_query = count_query.filter(orders::payment_status.eq(ps));
            }
            if let Some(cid) = customer_id {
                count_query = count_query.filter(orders::customer_id.eq(cid));
            }
            count_query.count().get_result(&mut conn).await?
        };

        let items: Vec<DbOrder> = base
            .order(orders::created_at.desc())
            .limit(limit)
            .offset(offset)
            .load(&mut conn)
            .await?;

        Ok((items, total))
    }

    pub async fn find(tenant: &TenantDb, id: i64) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let order = orders::table
            .filter(orders::id.eq(id))
            .first(&mut conn)
            .await?;
        Ok(order)
    }

    pub async fn get_all(tenant: &TenantDb) -> Result<Vec<Self>, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let orders = orders::table.load(&mut conn).await?;
        Ok(orders)
    }

    pub async fn get_by_customer_id(
        tenant: &TenantDb,
        customer_id: Uuid,
    ) -> Result<Vec<Self>, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let orders = orders::table
            .filter(orders::customer_id.eq(customer_id))
            .load(&mut conn)
            .await?;
        Ok(orders)
    }

    pub async fn find_by_payment_reference(
        tenant: &TenantDb,
        payment_reference: &str,
    ) -> Result<Option<Self>, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let order = orders::table
            .filter(orders::payment_reference.eq(payment_reference))
            .first(&mut conn)
            .await
            .optional()?;
        Ok(order)
    }

    pub async fn get_without_customer_id(tenant: &TenantDb) -> Result<Vec<Self>, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let orders = orders::table
            .filter(orders::customer_id.is_null())
            .load(&mut conn)
            .await?;
        Ok(orders)
    }

    pub async fn create(tenant: &TenantDb, order: DbOrder) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let insertable = InsertableDbOrder::from(&order);
        let db_order = diesel::insert_into(orders::table)
            .values(insertable)
            .get_result(&mut conn)
            .await?;
        Ok(db_order)
    }

    pub async fn create_conn(
        conn: &mut AsyncPgConnection,
        order: DbOrder,
    ) -> Result<Self, ShopsterError> {
        let insertable = InsertableDbOrder::from(&order);
        let db_order = diesel::insert_into(orders::table)
            .values(insertable)
            .get_result(conn)
            .await?;
        Ok(db_order)
    }

    /// Reads an order and locks its row until the surrounding transaction ends.
    pub async fn lock_conn(conn: &mut AsyncPgConnection, id: i64) -> Result<Self, ShopsterError> {
        let order = orders::table
            .filter(orders::id.eq(id))
            .for_update()
            .first(conn)
            .await?;
        Ok(order)
    }

    pub async fn update_conn(
        conn: &mut AsyncPgConnection,
        id: i64,
        changes: DbOrderChangeset,
    ) -> Result<Self, ShopsterError> {
        let db_order = diesel::update(orders::table)
            .filter(orders::id.eq(id))
            .set(changes)
            .get_result(conn)
            .await?;
        Ok(db_order)
    }

    pub async fn update_payment_reference(
        tenant: &TenantDb,
        id: i64,
        payment_reference: Option<&str>,
    ) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let db_order = diesel::update(orders::table)
            .filter(orders::id.eq(id))
            .set(orders::payment_reference.eq(payment_reference))
            .get_result(&mut conn)
            .await?;
        Ok(db_order)
    }

    pub async fn update_payment_status(
        tenant: &TenantDb,
        id: i64,
        payment_status: DbPaymentStatus,
    ) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let db_order = diesel::update(orders::table)
            .filter(orders::id.eq(id))
            .set(orders::payment_status.eq(payment_status))
            .get_result(&mut conn)
            .await?;
        Ok(db_order)
    }

    pub async fn delete_conn(
        conn: &mut AsyncPgConnection,
        id: i64,
    ) -> Result<usize, ShopsterError> {
        let res = diesel::delete(orders::table.filter(orders::id.eq(id)))
            .execute(conn)
            .await?;
        Ok(res)
    }
}
