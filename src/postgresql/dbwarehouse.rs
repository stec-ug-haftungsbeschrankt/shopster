use chrono::{NaiveDateTime, Utc};
use diesel::prelude::*;
use diesel::{self, Insertable, Queryable};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};

use crate::ShopsterError;
use crate::TenantDb;
use crate::schema::*;

#[derive(
    Debug, Serialize, Deserialize, Identifiable, PartialEq, Queryable, QueryableByName, Insertable,
)]
#[diesel(table_name = warehouse)]
pub struct DbWarehouse {
    pub id: i64,
    pub product_id: i64,
    pub in_stock: i64,
    pub reserved: i64,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub low_stock_threshold: Option<i64>,
}

/// The columns a manual stock update may change. `reserved` is owned by the order flow.
#[derive(Debug, AsChangeset)]
#[diesel(table_name = warehouse, treat_none_as_null = true)]
pub struct DbWarehouseChangeset {
    pub in_stock: i64,
    pub updated_at: Option<NaiveDateTime>,
    pub low_stock_threshold: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Insertable)]
#[diesel(table_name = warehouse)]
pub struct InsertableDbWarehouse {
    pub product_id: i64,
    pub in_stock: i64,
    pub reserved: i64,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub low_stock_threshold: Option<i64>,
}

impl From<&DbWarehouse> for InsertableDbWarehouse {
    fn from(item: &DbWarehouse) -> Self {
        InsertableDbWarehouse {
            product_id: item.product_id,
            in_stock: item.in_stock,
            reserved: item.reserved,
            created_at: item.created_at,
            updated_at: item.updated_at,
            low_stock_threshold: item.low_stock_threshold,
        }
    }
}

impl DbWarehouse {
    pub async fn find_by_product_id(
        tenant: &TenantDb,
        product_id: i64,
    ) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let item = warehouse::table
            .filter(warehouse::product_id.eq(product_id))
            .first(&mut conn)
            .await?;
        Ok(item)
    }

    /// Returns warehouse items where `in_stock - reserved <= effective_threshold`.
    /// The effective threshold per item is `low_stock_threshold.unwrap_or(default_threshold)`.
    pub async fn get_low_stock(
        tenant: &TenantDb,
        default_threshold: i64,
    ) -> Result<Vec<Self>, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        // COALESCE(low_stock_threshold, default_threshold) gives the per-item threshold.
        let items = diesel::sql_query(
            "SELECT * FROM warehouse WHERE (in_stock - reserved) <= COALESCE(low_stock_threshold, $1)"
        )
        .bind::<diesel::sql_types::BigInt, _>(default_threshold)
        .load(&mut conn).await?;
        Ok(items)
    }

    pub async fn get_all(tenant: &TenantDb) -> Result<Vec<Self>, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let items = warehouse::table.load(&mut conn).await?;
        Ok(items)
    }

    pub async fn create(tenant: &TenantDb, item: DbWarehouse) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let insertable = InsertableDbWarehouse::from(&item);
        let db_item = diesel::insert_into(warehouse::table)
            .values(insertable)
            .get_result(&mut conn)
            .await?;
        Ok(db_item)
    }

    pub async fn update_by_product_id(
        tenant: &TenantDb,
        product_id: i64,
        item: DbWarehouse,
    ) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let db_item = diesel::update(warehouse::table)
            .filter(warehouse::product_id.eq(product_id))
            .set(DbWarehouseChangeset {
                in_stock: item.in_stock,
                updated_at: item.updated_at,
                low_stock_threshold: item.low_stock_threshold,
            })
            .get_result(&mut conn)
            .await?;
        Ok(db_item)
    }

    pub async fn delete_by_product_id(
        tenant: &TenantDb,
        product_id: i64,
    ) -> Result<usize, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let res = diesel::delete(warehouse::table.filter(warehouse::product_id.eq(product_id)))
            .execute(&mut conn)
            .await?;
        Ok(res)
    }

    pub async fn apply_reserved_delta(
        tenant: &TenantDb,
        product_id: i64,
        delta: i64,
    ) -> Result<Self, ShopsterError> {
        let pool = tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;
        Self::apply_reserved_delta_conn(&mut conn, product_id, delta).await
    }

    /// Adjusts `reserved` by `delta`. A positive delta only succeeds if that many units are
    /// still unreserved (`in_stock - reserved >= delta`); a product without a warehouse row
    /// has no stock. Check and update happen in one statement, so concurrent callers
    /// cannot oversell.
    pub async fn apply_reserved_delta_conn(
        conn: &mut AsyncPgConnection,
        product_id: i64,
        delta: i64,
    ) -> Result<Self, ShopsterError> {
        let changes = (
            warehouse::reserved.eq(warehouse::reserved + delta),
            warehouse::updated_at.eq(Some(Utc::now().naive_utc())),
        );
        let row = diesel::update(warehouse::table)
            .filter(warehouse::product_id.eq(product_id))
            .filter((warehouse::reserved + delta).ge(0i64));

        // Releasing must keep working even if a row is already oversold.
        let result = if delta > 0 {
            row.filter((warehouse::in_stock - warehouse::reserved).ge(delta))
                .set(changes)
                .get_result::<DbWarehouse>(conn)
                .await
        } else {
            row.set(changes).get_result::<DbWarehouse>(conn).await
        };

        match result {
            Ok(updated) => Ok(updated),
            Err(diesel::result::Error::NotFound) if delta > 0 => {
                let available = Self::find_by_product_id_conn(conn, product_id)
                    .await?
                    .map_or(0, |item| (item.in_stock - item.reserved).max(0));
                Err(ShopsterError::InsufficientStock {
                    product_id,
                    available,
                })
            }
            Err(diesel::result::Error::NotFound) => Err(ShopsterError::InvalidOperationError(
                "Reserved stock cannot be negative".to_string(),
            )),
            Err(e) => Err(ShopsterError::DatabaseError(e)),
        }
    }

    /// Books reserved units out of the warehouse: lowers `in_stock` and `reserved` together.
    pub async fn ship_reserved_conn(
        conn: &mut AsyncPgConnection,
        product_id: i64,
        quantity: i64,
    ) -> Result<(), ShopsterError> {
        let updated = diesel::update(warehouse::table)
            .filter(warehouse::product_id.eq(product_id))
            .filter(warehouse::in_stock.ge(quantity))
            .filter(warehouse::reserved.ge(quantity))
            .set((
                warehouse::in_stock.eq(warehouse::in_stock - quantity),
                warehouse::reserved.eq(warehouse::reserved - quantity),
                warehouse::updated_at.eq(Some(Utc::now().naive_utc())),
            ))
            .execute(conn)
            .await?;

        if updated == 1 {
            return Ok(());
        }

        match Self::find_by_product_id_conn(conn, product_id).await? {
            Some(item) if item.in_stock >= quantity => {
                Err(ShopsterError::InvalidOperationError(format!(
                    "Cannot ship product {product_id}: only {} of {quantity} units are reserved",
                    item.reserved
                )))
            }
            item => Err(ShopsterError::InsufficientStock {
                product_id,
                available: item.map_or(0, |item| item.in_stock),
            }),
        }
    }

    async fn find_by_product_id_conn(
        conn: &mut AsyncPgConnection,
        product_id: i64,
    ) -> Result<Option<Self>, ShopsterError> {
        Ok(warehouse::table
            .filter(warehouse::product_id.eq(product_id))
            .first(conn)
            .await
            .optional()?)
    }
}
