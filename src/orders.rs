//! Order management and processing.

use chrono::{NaiveDateTime, Utc};
use std::collections::BTreeMap;
use std::fmt;
use uuid::Uuid;

use diesel_async::AsyncConnection;

use crate::TenantDb;
use crate::baskets::Baskets;
use crate::error::ShopsterError;
use crate::postgresql::dborder::DbOrder;
use crate::postgresql::dborder::DbOrderChangeset;
use crate::postgresql::dborder::DbOrderItem;
use crate::postgresql::dborder::DbOrderStatus;
use crate::postgresql::dborder::DbPaymentStatus;
use crate::postgresql::dbwarehouse::DbWarehouse;
use crate::validation::{self, invalid};

/// Filter for [`Orders::list`].
#[derive(Debug, Clone, Default)]
pub struct OrderListFilter {
    pub status: Option<OrderStatus>,
    pub payment_status: Option<PaymentStatus>,
    pub customer_id: Option<Uuid>,
}

/// The lifecycle status of an order.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum OrderStatus {
    New,
    InProgress,
    ReadyToShip,
    Shipping,
    Done,
    Cancelled,
}

impl fmt::Display for OrderStatus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl From<DbOrderStatus> for OrderStatus {
    fn from(status: DbOrderStatus) -> Self {
        match status {
            DbOrderStatus::New => OrderStatus::New,
            DbOrderStatus::InProgress => OrderStatus::InProgress,
            DbOrderStatus::ReadyToShip => OrderStatus::ReadyToShip,
            DbOrderStatus::Shipping => OrderStatus::Shipping,
            DbOrderStatus::Done => OrderStatus::Done,
            DbOrderStatus::Cancelled => OrderStatus::Cancelled,
        }
    }
}

impl From<OrderStatus> for DbOrderStatus {
    fn from(status: OrderStatus) -> Self {
        match status {
            OrderStatus::New => DbOrderStatus::New,
            OrderStatus::InProgress => DbOrderStatus::InProgress,
            OrderStatus::ReadyToShip => DbOrderStatus::ReadyToShip,
            OrderStatus::Shipping => DbOrderStatus::Shipping,
            OrderStatus::Done => DbOrderStatus::Done,
            OrderStatus::Cancelled => DbOrderStatus::Cancelled,
        }
    }
}

/// The payment status of an order, tracked independently of fulfillment.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum PaymentStatus {
    Pending,
    Paid,
    Failed,
    Refunded,
}

impl fmt::Display for PaymentStatus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl From<DbPaymentStatus> for PaymentStatus {
    fn from(status: DbPaymentStatus) -> Self {
        match status {
            DbPaymentStatus::Pending => PaymentStatus::Pending,
            DbPaymentStatus::Paid => PaymentStatus::Paid,
            DbPaymentStatus::Failed => PaymentStatus::Failed,
            DbPaymentStatus::Refunded => PaymentStatus::Refunded,
        }
    }
}

impl From<PaymentStatus> for DbPaymentStatus {
    fn from(status: PaymentStatus) -> Self {
        match status {
            PaymentStatus::Pending => DbPaymentStatus::Pending,
            PaymentStatus::Paid => DbPaymentStatus::Paid,
            PaymentStatus::Failed => DbPaymentStatus::Failed,
            PaymentStatus::Refunded => DbPaymentStatus::Refunded,
        }
    }
}

/// Price information captured in an order item.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderItemPrice {
    pub amount: i64,
    pub currency: String,
}

/// A snapshot of a product as it was at order time.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderItemSnapshot {
    pub id: i64,
    pub product_id: i64,
    pub quantity: i64,
    pub article_number: String,
    pub gtin: String,
    pub title: String,
    pub short_description: String,
    pub description: String,
    pub tags: Vec<String>,
    pub title_image: String,
    pub additional_images: Vec<String>,
    pub price: OrderItemPrice,
    pub weight: i64,
}

impl From<&DbOrderItem> for OrderItemSnapshot {
    fn from(db_item: &DbOrderItem) -> Self {
        let tags = validation::split_list(&db_item.tags);
        let additional_images = validation::split_list(&db_item.additional_images);

        OrderItemSnapshot {
            id: db_item.id,
            product_id: db_item.product_id,
            quantity: db_item.quantity,
            article_number: db_item.article_number.clone(),
            gtin: db_item.gtin.clone(),
            title: db_item.title.clone(),
            short_description: db_item.short_description.clone(),
            description: db_item.description.clone(),
            tags,
            title_image: db_item.title_image.clone(),
            additional_images,
            price: OrderItemPrice {
                amount: db_item.price,
                currency: db_item.currency.clone(),
            },
            weight: db_item.weight as i64,
        }
    }
}

impl From<&OrderItemSnapshot> for DbOrderItem {
    fn from(item: &OrderItemSnapshot) -> Self {
        DbOrderItem {
            id: item.id,
            order_id: 0,
            product_id: item.product_id,
            quantity: item.quantity,
            article_number: item.article_number.clone(),
            gtin: item.gtin.clone(),
            title: item.title.clone(),
            short_description: item.short_description.clone(),
            description: item.description.clone(),
            tags: item.tags.join("|"),
            title_image: item.title_image.clone(),
            additional_images: item.additional_images.join("|"),
            price: item.price.amount,
            currency: item.price.currency.clone(),
            weight: item.weight as i32,
            created_at: Utc::now().naive_utc(),
        }
    }
}

/// A complete order.
pub struct Order {
    pub id: i64,
    pub customer_id: Option<Uuid>,
    pub status: OrderStatus,
    pub delivery_address: String,
    pub billing_address: String,
    pub items: Vec<OrderItemSnapshot>,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub payment_reference: Option<String>,
    pub payment_status: PaymentStatus,
    pub coupon_code: Option<String>,
    pub discount_amount: Option<i64>,
    pub charged_total: Option<i64>,
    /// Email address of the guest customer (set when `customer_id` is `None`).
    pub contact_email: Option<String>,
    /// Full name of the guest customer (set when `customer_id` is `None`).
    pub contact_name: Option<String>,
}

impl From<&Order> for DbOrder {
    fn from(order: &Order) -> Self {
        DbOrder {
            id: order.id,
            customer_id: order.customer_id,
            status: order.status.into(),
            delivery_address: order.delivery_address.clone(),
            billing_address: order.billing_address.clone(),
            created_at: Utc::now().naive_utc(),
            updated_at: Some(Utc::now().naive_utc()),
            payment_reference: order.payment_reference.clone(),
            payment_status: order.payment_status.into(),
            coupon_code: order.coupon_code.clone(),
            discount_amount: order.discount_amount,
            charged_total: order.charged_total,
            contact_email: order.contact_email.clone(),
            contact_name: order.contact_name.clone(),
        }
    }
}

/// Handler for order management operations.
pub struct Orders {
    tenant: TenantDb,
}

impl Orders {
    pub fn new(tenant: TenantDb) -> Self {
        Orders { tenant }
    }

    fn is_reserving_status(status: OrderStatus) -> bool {
        matches!(
            status,
            OrderStatus::New | OrderStatus::InProgress | OrderStatus::ReadyToShip
        )
    }

    fn is_valid_transition(from: OrderStatus, to: OrderStatus) -> bool {
        matches!(
            (from, to),
            (OrderStatus::New, OrderStatus::InProgress)
                | (OrderStatus::InProgress, OrderStatus::ReadyToShip)
                | (OrderStatus::ReadyToShip, OrderStatus::Shipping)
                | (OrderStatus::Shipping, OrderStatus::Done)
                | (OrderStatus::New, OrderStatus::Cancelled)
                | (OrderStatus::InProgress, OrderStatus::Cancelled)
                | (OrderStatus::ReadyToShip, OrderStatus::Cancelled)
                | (OrderStatus::Shipping, OrderStatus::Cancelled)
        )
    }

    /// Allowed payment status changes. `Refunded` is final.
    fn is_valid_payment_transition(from: PaymentStatus, to: PaymentStatus) -> bool {
        matches!(
            (from, to),
            (PaymentStatus::Pending, PaymentStatus::Paid)
                | (PaymentStatus::Pending, PaymentStatus::Failed)
                | (PaymentStatus::Failed, PaymentStatus::Pending)
                | (PaymentStatus::Failed, PaymentStatus::Paid)
                | (PaymentStatus::Paid, PaymentStatus::Refunded)
        )
    }

    /// Checks everything about a new order that does not need the database.
    fn validate_new_order(order: &Order) -> Result<(), ShopsterError> {
        if order.delivery_address.trim().is_empty() {
            return Err(invalid("Delivery address cannot be empty"));
        }
        if order.billing_address.trim().is_empty() {
            return Err(invalid("Billing address cannot be empty"));
        }
        if order.status != OrderStatus::New {
            return Err(invalid("A new order must have the status New"));
        }
        let Some(first) = order.items.first() else {
            return Err(invalid("An order needs at least one item"));
        };
        for item in &order.items {
            validation::validate_quantity(item.quantity)?;
            validation::validate_non_negative(item.price.amount, "Price")?;
            validation::validate_currency(&item.price.currency)?;
            validation::validate_weight(item.weight)?;
            validation::validate_list_values(&item.tags, "Tags")?;
            validation::validate_list_values(&item.additional_images, "Images")?;
            if item.price.currency != first.price.currency {
                return Err(invalid("All order items must use the same currency"));
            }
        }
        if let Some(total) = order.charged_total {
            validation::validate_non_negative(total, "Charged total")?;
        }
        if let Some(discount) = order.discount_amount {
            validation::validate_non_negative(discount, "Discount")?;
        }
        Ok(())
    }

    /// Total quantity per product, ordered by product id so that concurrent transactions
    /// lock warehouse rows in the same order and cannot deadlock.
    fn quantities_by_product(items: &[DbOrderItem]) -> Result<BTreeMap<i64, i64>, ShopsterError> {
        let mut quantities = BTreeMap::new();
        for item in items {
            let total: &mut i64 = quantities.entry(item.product_id).or_insert(0);
            *total = total.checked_add(item.quantity).ok_or_else(|| {
                ShopsterError::InvalidOperationError("Order quantity is too large".to_string())
            })?;
        }
        Ok(quantities)
    }

    /// Lists orders with optional filtering and pagination. Returns (items, total_count).
    pub async fn list(
        &self,
        filter: OrderListFilter,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Order>, i64), ShopsterError> {
        let limit = validation::clamp_limit(limit);
        let offset = if offset < 0 { 0 } else { offset };

        let (db_orders, total) = DbOrder::list(
            &self.tenant,
            filter.status.map(DbOrderStatus::from),
            filter.payment_status.map(DbPaymentStatus::from),
            filter.customer_id,
            limit,
            offset,
        )
        .await?;

        let mut orders = Vec::new();
        for db_order in db_orders {
            let db_items = DbOrderItem::get_for_order(&self.tenant, db_order.id).await?;
            let items = db_items.iter().map(OrderItemSnapshot::from).collect();
            orders.push(Order {
                id: db_order.id,
                customer_id: db_order.customer_id,
                status: db_order.status.into(),
                delivery_address: db_order.delivery_address,
                billing_address: db_order.billing_address,
                items,
                created_at: db_order.created_at,
                updated_at: db_order.updated_at,
                payment_reference: db_order.payment_reference,
                payment_status: db_order.payment_status.into(),
                coupon_code: db_order.coupon_code,
                discount_amount: db_order.discount_amount,
                charged_total: db_order.charged_total,
                contact_email: db_order.contact_email,
                contact_name: db_order.contact_name,
            });
        }

        Ok((orders, total))
    }

    pub async fn get_all(&self) -> Result<Vec<Order>, ShopsterError> {
        let db_orders = DbOrder::get_all(&self.tenant).await?;
        let mut orders = Vec::new();

        for db_order in db_orders {
            let db_items = DbOrderItem::get_for_order(&self.tenant, db_order.id).await?;
            let items = db_items.iter().map(OrderItemSnapshot::from).collect();

            orders.push(Order {
                id: db_order.id,
                customer_id: db_order.customer_id,
                status: db_order.status.into(),
                delivery_address: db_order.delivery_address,
                billing_address: db_order.billing_address,
                items,
                created_at: db_order.created_at,
                updated_at: db_order.updated_at,
                payment_reference: db_order.payment_reference,
                payment_status: db_order.payment_status.into(),
                coupon_code: db_order.coupon_code,
                discount_amount: db_order.discount_amount,
                charged_total: db_order.charged_total,
                contact_email: db_order.contact_email,
                contact_name: db_order.contact_name,
            });
        }

        Ok(orders)
    }

    pub async fn get_by_id(&self, order_id: i64) -> Result<Order, ShopsterError> {
        let db_order = DbOrder::find(&self.tenant, order_id).await?;
        let db_items = DbOrderItem::get_for_order(&self.tenant, db_order.id).await?;
        let items = db_items.iter().map(OrderItemSnapshot::from).collect();

        Ok(Order {
            id: db_order.id,
            customer_id: db_order.customer_id,
            status: db_order.status.into(),
            delivery_address: db_order.delivery_address,
            billing_address: db_order.billing_address,
            items,
            created_at: db_order.created_at,
            updated_at: db_order.updated_at,
            payment_reference: db_order.payment_reference,
            payment_status: db_order.payment_status.into(),
            coupon_code: db_order.coupon_code,
            discount_amount: db_order.discount_amount,
            charged_total: db_order.charged_total,
            contact_email: db_order.contact_email,
            contact_name: db_order.contact_name,
        })
    }

    pub async fn get_by_customer_id(&self, customer_id: Uuid) -> Result<Vec<Order>, ShopsterError> {
        let db_orders = DbOrder::get_by_customer_id(&self.tenant, customer_id).await?;
        let mut orders = Vec::new();

        for db_order in db_orders {
            let db_items = DbOrderItem::get_for_order(&self.tenant, db_order.id).await?;
            let items = db_items.iter().map(OrderItemSnapshot::from).collect();

            orders.push(Order {
                id: db_order.id,
                customer_id: db_order.customer_id,
                status: db_order.status.into(),
                delivery_address: db_order.delivery_address,
                billing_address: db_order.billing_address,
                items,
                created_at: db_order.created_at,
                updated_at: db_order.updated_at,
                payment_reference: db_order.payment_reference,
                payment_status: db_order.payment_status.into(),
                coupon_code: db_order.coupon_code,
                discount_amount: db_order.discount_amount,
                charged_total: db_order.charged_total,
                contact_email: db_order.contact_email,
                contact_name: db_order.contact_name,
            });
        }

        Ok(orders)
    }

    pub async fn get_without_customer_id(&self) -> Result<Vec<Order>, ShopsterError> {
        let db_orders = DbOrder::get_without_customer_id(&self.tenant).await?;
        let mut orders = Vec::new();

        for db_order in db_orders {
            let db_items = DbOrderItem::get_for_order(&self.tenant, db_order.id).await?;
            let items = db_items.iter().map(OrderItemSnapshot::from).collect();

            orders.push(Order {
                id: db_order.id,
                customer_id: db_order.customer_id,
                status: db_order.status.into(),
                delivery_address: db_order.delivery_address,
                billing_address: db_order.billing_address,
                items,
                created_at: db_order.created_at,
                updated_at: db_order.updated_at,
                payment_reference: db_order.payment_reference,
                payment_status: db_order.payment_status.into(),
                coupon_code: db_order.coupon_code,
                discount_amount: db_order.discount_amount,
                charged_total: db_order.charged_total,
                contact_email: db_order.contact_email,
                contact_name: db_order.contact_name,
            });
        }

        Ok(orders)
    }

    pub async fn get_by_payment_reference(
        &self,
        payment_reference: &str,
    ) -> Result<Option<Order>, ShopsterError> {
        let Some(db_order) =
            DbOrder::find_by_payment_reference(&self.tenant, payment_reference).await?
        else {
            return Ok(None);
        };
        let db_items = DbOrderItem::get_for_order(&self.tenant, db_order.id).await?;
        let items = db_items.iter().map(OrderItemSnapshot::from).collect();

        Ok(Some(Order {
            id: db_order.id,
            customer_id: db_order.customer_id,
            status: db_order.status.into(),
            delivery_address: db_order.delivery_address,
            billing_address: db_order.billing_address,
            items,
            created_at: db_order.created_at,
            updated_at: db_order.updated_at,
            payment_reference: db_order.payment_reference,
            payment_status: db_order.payment_status.into(),
            coupon_code: db_order.coupon_code,
            discount_amount: db_order.discount_amount,
            charged_total: db_order.charged_total,
            contact_email: db_order.contact_email,
            contact_name: db_order.contact_name,
        }))
    }

    /// Inserts a new order and reserves warehouse stock atomically.
    ///
    /// # Stock reservation
    ///
    /// For orders with status `New`, `InProgress`, or `ReadyToShip`, this method
    /// increments the `reserved` counter in the warehouse for each item as part of
    /// the same database transaction. Callers that use [`Orders::create_from_basket`]
    /// must not perform a separate reservation — it is already handled here.
    ///
    /// # Validation
    ///
    /// A new order needs the status [`OrderStatus::New`], both addresses and at least one
    /// item. Quantities are 1 to [`MAX_ITEM_QUANTITY`](crate::MAX_ITEM_QUANTITY), prices
    /// are not negative and all items share one ISO 4217 currency. Prices are stored as
    /// given: they are **not** compared with the product catalog.
    ///
    /// # Errors
    ///
    /// [`ShopsterError::InvalidOperationError`] if the order is invalid.
    ///
    /// [`ShopsterError::InsufficientStock`] if a product has fewer unreserved units than
    /// ordered (a product without a warehouse entry has none). Nothing is stored then.
    pub async fn insert(&self, order: &Order) -> Result<Order, ShopsterError> {
        Self::validate_new_order(order)?;

        let pool = self.tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let db_order = DbOrder::from(order);
        let mut db_items_input: Vec<DbOrderItem> =
            order.items.iter().map(DbOrderItem::from).collect();

        conn.transaction(async |conn| {
            let created_order = DbOrder::create_conn(conn, db_order).await?;

            for db_item in &mut db_items_input {
                db_item.order_id = created_order.id;
            }
            let created_items = DbOrderItem::create_for_order_conn(conn, db_items_input).await?;
            let items: Vec<OrderItemSnapshot> =
                created_items.iter().map(OrderItemSnapshot::from).collect();

            // Every new order starts as `New`, so its stock is always reserved.
            for (product_id, quantity) in Self::quantities_by_product(&created_items)? {
                DbWarehouse::apply_reserved_delta_conn(conn, product_id, quantity).await?;
            }

            Ok(Order {
                id: created_order.id,
                customer_id: created_order.customer_id,
                status: created_order.status.into(),
                delivery_address: created_order.delivery_address,
                billing_address: created_order.billing_address,
                items,
                created_at: created_order.created_at,
                updated_at: created_order.updated_at,
                payment_reference: created_order.payment_reference,
                payment_status: created_order.payment_status.into(),
                coupon_code: created_order.coupon_code,
                discount_amount: created_order.discount_amount,
                charged_total: created_order.charged_total,
                contact_email: created_order.contact_email,
                contact_name: created_order.contact_name,
            })
        })
        .await
    }

    /// Updates an order's status, addresses, customer and contact fields.
    ///
    /// Payment status, payment reference, discount fields and `created_at` are **not**
    /// written, so a stale `Order` cannot undo a payment recorded in the meantime.
    ///
    /// `customer_id`, `contact_email` and `contact_name` are cleared when they are `None`.
    ///
    /// Items cannot be changed: `order.items` must match the stored items, otherwise the
    /// call fails and nothing is written. Use [`Orders::update_payment_status`] and
    /// [`Orders::set_payment_reference`] for payment data. The returned `Order` reflects
    /// what is stored.
    ///
    /// # Stock
    ///
    /// `ReadyToShip -> Shipping` lowers `in_stock` and `reserved` by the ordered
    /// quantities; cancelling before that releases the reservation. Cancelling a shipped
    /// order does not restock: book returns explicitly in the warehouse.
    ///
    /// The order row is locked while the transition is validated and booked, so concurrent
    /// calls are applied one after another.
    pub async fn update(&self, order: &Order) -> Result<Order, ShopsterError> {
        let pool = self.tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let order_id = order.id;
        let mut expected_items = order.items.clone();
        expected_items.sort_by_key(|item| item.id);
        let next_status = order.status;
        let changes = DbOrderChangeset {
            customer_id: order.customer_id,
            status: next_status.into(),
            delivery_address: order.delivery_address.clone(),
            billing_address: order.billing_address.clone(),
            updated_at: Some(Utc::now().naive_utc()),
            contact_email: order.contact_email.clone(),
            contact_name: order.contact_name.clone(),
        };

        conn.transaction(async |conn| {
            let previous_status: OrderStatus =
                DbOrder::lock_conn(conn, order_id).await?.status.into();

            if previous_status != next_status
                && !Self::is_valid_transition(previous_status, next_status)
            {
                return Err(ShopsterError::InvalidOperationError(format!(
                    "Invalid order status transition: {} -> {}",
                    previous_status, next_status
                )));
            }

            let db_items = DbOrderItem::get_for_order_conn(conn, order_id).await?;
            let mut stored_items: Vec<OrderItemSnapshot> =
                db_items.iter().map(OrderItemSnapshot::from).collect();
            stored_items.sort_by_key(|item| item.id);
            if stored_items != expected_items {
                return Err(invalid("Order items cannot be changed"));
            }

            // Valid transitions never go back into a reserving status.
            if Self::is_reserving_status(previous_status) && !Self::is_reserving_status(next_status)
            {
                for (product_id, quantity) in Self::quantities_by_product(&db_items)? {
                    if next_status == OrderStatus::Shipping {
                        DbWarehouse::ship_reserved_conn(conn, product_id, quantity).await?;
                    } else {
                        DbWarehouse::apply_reserved_delta_conn(conn, product_id, -quantity).await?;
                    }
                }
            }

            let updated_order = DbOrder::update_conn(conn, order_id, changes).await?;

            Ok(Order {
                id: updated_order.id,
                customer_id: updated_order.customer_id,
                status: updated_order.status.into(),
                delivery_address: updated_order.delivery_address,
                billing_address: updated_order.billing_address,
                items: db_items.iter().map(OrderItemSnapshot::from).collect(),
                created_at: updated_order.created_at,
                updated_at: updated_order.updated_at,
                payment_reference: updated_order.payment_reference,
                payment_status: updated_order.payment_status.into(),
                coupon_code: updated_order.coupon_code,
                discount_amount: updated_order.discount_amount,
                charged_total: updated_order.charged_total,
                contact_email: updated_order.contact_email,
                contact_name: updated_order.contact_name,
            })
        })
        .await
    }

    /// Deletes an order, releasing its reservation if it still holds one. Both happen in
    /// one transaction with the order row locked.
    ///
    /// Only orders that are `New` or `Cancelled` and whose payment is `Pending` or `Failed`
    /// can be deleted. All others are business records that have to be retained.
    pub async fn remove(&self, order_id: i64) -> Result<bool, ShopsterError> {
        let pool = self.tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        conn.transaction(async |conn| {
            let stored = DbOrder::lock_conn(conn, order_id).await?;
            let status: OrderStatus = stored.status.into();
            let payment_status: PaymentStatus = stored.payment_status.into();

            if !matches!(status, OrderStatus::New | OrderStatus::Cancelled)
                || !matches!(payment_status, PaymentStatus::Pending | PaymentStatus::Failed)
            {
                return Err(invalid(format!(
                    "Order cannot be deleted in status {status} with payment status {payment_status:?}"
                )));
            }

            if Self::is_reserving_status(status) {
                let db_items = DbOrderItem::get_for_order_conn(conn, order_id).await?;
                for (product_id, quantity) in Self::quantities_by_product(&db_items)? {
                    DbWarehouse::apply_reserved_delta_conn(conn, product_id, -quantity).await?;
                }
            }

            Ok(DbOrder::delete_conn(conn, order_id).await? > 0)
        }).await
    }

    /// Creates an order from a basket in a single atomic transaction.
    ///
    /// # Stock reservation
    ///
    /// This method calls [`Orders::insert`] internally, which reserves warehouse stock
    /// for every item as part of the same transaction. Callers must **not** reserve stock
    /// separately before calling this method — doing so will double-count the reservation.
    /// Stock is released automatically when the order transitions to `Cancelled` via
    /// [`Orders::update`]. For guest (storefront) orders where `customer_id` will be
    /// `None`, pass `contact_email` and `contact_name` so later notifications and admin
    /// views have a name and email to work with.
    #[allow(clippy::too_many_arguments)] // Grouping them would break the public API.
    pub async fn create_from_basket(
        &self,
        basket_id: Uuid,
        delivery_address: String,
        billing_address: String,
        payment_reference: Option<String>,
        payment_status: PaymentStatus,
        contact_email: Option<String>,
        contact_name: Option<String>,
    ) -> Result<Order, ShopsterError> {
        let baskets = Baskets::new(self.tenant.clone());
        let basket_items = baskets.get_products_with_details(basket_id).await?;

        let mut items = Vec::new();
        for basket_item in basket_items {
            let product = basket_item.product;
            let price = product.price.ok_or_else(|| {
                ShopsterError::InvalidOperationError("Product price missing".to_string())
            })?;

            items.push(OrderItemSnapshot {
                id: 0,
                product_id: product.id,
                quantity: basket_item.quantity,
                article_number: product.article_number,
                gtin: product.gtin,
                title: product.title,
                short_description: product.short_description,
                description: product.description,
                tags: product.tags,
                title_image: product.image_url,
                additional_images: product.additional_images,
                price: OrderItemPrice {
                    amount: price.amount,
                    currency: price.currency,
                },
                weight: product.weight,
            });
        }

        let order = Order {
            id: 0,
            customer_id: None,
            status: OrderStatus::New,
            delivery_address,
            billing_address,
            items,
            created_at: Utc::now().naive_utc(),
            updated_at: None,
            payment_reference,
            payment_status,
            coupon_code: None,
            discount_amount: None,
            charged_total: None,
            contact_email,
            contact_name,
        };

        self.insert(&order).await
    }

    /// Stores (or clears) the external payment reference of an order, e.g. a Stripe
    /// Checkout Session id.
    pub async fn set_payment_reference(
        &self,
        order_id: i64,
        payment_reference: Option<&str>,
    ) -> Result<Order, ShopsterError> {
        DbOrder::update_payment_reference(&self.tenant, order_id, payment_reference).await?;
        self.get_by_id(order_id).await
    }

    /// Updates an order's payment status independently of its fulfillment status.
    ///
    /// This bypasses fulfillment transition validation, since payment state changes
    /// (e.g. a Stripe webhook confirming or refunding a payment) are orthogonal to
    /// the order's shipping lifecycle.
    ///
    /// Allowed changes: `Pending` to `Paid` or `Failed`, `Failed` to `Pending` or `Paid`,
    /// and `Paid` to `Refunded`. Setting the current status again does nothing, so a
    /// webhook can safely be delivered twice. Every other change, e.g. a late `Failed`
    /// after `Paid`, returns [`ShopsterError::InvalidOperationError`].
    pub async fn update_payment_status(
        &self,
        order_id: i64,
        payment_status: PaymentStatus,
    ) -> Result<Order, ShopsterError> {
        let pool = self.tenant.pool().await?;
        let mut conn = pool
            .get()
            .await
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;

        let updated_order = conn
            .transaction(async |conn| {
                let stored = DbOrder::lock_conn(conn, order_id).await?;
                let previous: PaymentStatus = stored.payment_status.into();

                if previous == payment_status {
                    return Ok::<_, ShopsterError>(stored);
                }
                if !Self::is_valid_payment_transition(previous, payment_status) {
                    return Err(invalid(format!(
                        "Invalid payment status transition: {previous:?} -> {payment_status:?}"
                    )));
                }
                DbOrder::update_payment_status_conn(conn, order_id, payment_status.into()).await
            })
            .await?;
        drop(conn);

        let db_items = DbOrderItem::get_for_order(&self.tenant, updated_order.id).await?;
        let items = db_items.iter().map(OrderItemSnapshot::from).collect();

        Ok(Order {
            id: updated_order.id,
            customer_id: updated_order.customer_id,
            status: updated_order.status.into(),
            delivery_address: updated_order.delivery_address,
            billing_address: updated_order.billing_address,
            items,
            created_at: updated_order.created_at,
            updated_at: updated_order.updated_at,
            payment_reference: updated_order.payment_reference,
            payment_status: updated_order.payment_status.into(),
            coupon_code: updated_order.coupon_code,
            discount_amount: updated_order.discount_amount,
            charged_total: updated_order.charged_total,
            contact_email: updated_order.contact_email,
            contact_name: updated_order.contact_name,
        })
    }
}
