//! Regression tests for issues #70 to #73: stock booking, overselling, concurrent status
//! changes and lost payment updates.
mod common;

use chrono::Utc;
use stec_shopster::error::ShopsterError;
use stec_shopster::orders::{Order, OrderItemPrice, OrderItemSnapshot, OrderStatus, PaymentStatus};
use stec_shopster::products::{Price, Product};
use stec_shopster::warehouse::WarehouseItem;
use stec_shopster::{DatabaseSelector, Shopster};
use stec_tenet::Storage;
use uuid::Uuid;

use crate::common::test_harness;

async fn shop(tenet_url: String, shop_url: String) -> (Shopster, Uuid) {
    let tenet = common::tenet(tenet_url).await;
    let tenant = tenet
        .create_tenant(format!("critical_{}", Uuid::new_v4().simple()))
        .await
        .unwrap();
    tenant
        .add_storage(&Storage::new_postgresql_database(shop_url, tenant.id))
        .await
        .unwrap();
    (Shopster::new(DatabaseSelector::new(tenet)), tenant.id)
}

/// Creates a product and, if `stock` is given, its warehouse entry.
async fn product(shop: &Shopster, tenant: Uuid, stock: Option<i64>) -> i64 {
    let number = Uuid::new_v4().simple().to_string();
    let product = shop
        .products(tenant)
        .unwrap()
        .insert(&Product {
            id: 0,
            article_number: number.clone(),
            gtin: number,
            title: "Product".to_string(),
            short_description: "s".to_string(),
            description: "d".to_string(),
            tags: Vec::new(),
            image_url: "i".to_string(),
            additional_images: Vec::new(),
            price: Some(Price {
                amount: 100,
                currency: "EUR".to_string(),
            }),
            weight: 1,
            created_at: Utc::now().naive_utc(),
            updated_at: None,
        })
        .await
        .unwrap();

    if let Some(in_stock) = stock {
        shop.warehouse(tenant)
            .unwrap()
            .insert(&WarehouseItem {
                id: 0,
                product_id: product.id,
                in_stock,
                reserved: 0,
                low_stock_threshold: None,
                created_at: Utc::now().naive_utc(),
                updated_at: None,
            })
            .await
            .unwrap();
    }
    product.id
}

fn order(items: &[(i64, i64)]) -> Order {
    Order {
        id: 0,
        customer_id: None,
        status: OrderStatus::New,
        delivery_address: "Street 1".to_string(),
        billing_address: "Street 1".to_string(),
        items: items
            .iter()
            .map(|&(product_id, quantity)| OrderItemSnapshot {
                id: 0,
                product_id,
                quantity,
                article_number: "a".to_string(),
                gtin: "g".to_string(),
                title: "t".to_string(),
                short_description: "s".to_string(),
                description: "d".to_string(),
                tags: Vec::new(),
                title_image: "i".to_string(),
                additional_images: Vec::new(),
                price: OrderItemPrice {
                    amount: 100,
                    currency: "EUR".to_string(),
                },
                weight: 1,
            })
            .collect(),
        created_at: Utc::now().naive_utc(),
        updated_at: None,
        payment_reference: None,
        payment_status: PaymentStatus::Pending,
        coupon_code: None,
        discount_amount: None,
        charged_total: None,
        contact_email: None,
        contact_name: None,
    }
}

async fn stock(shop: &Shopster, tenant: Uuid, product_id: i64) -> (i64, i64) {
    let item = shop
        .warehouse(tenant)
        .unwrap()
        .get_by_product_id(product_id)
        .await
        .unwrap();
    (item.in_stock, item.reserved)
}

#[tokio::test]
async fn shipping_books_stock_out_once_across_the_whole_lifecycle() {
    test_harness(|tenet_url, shop_url| async move {
        let (shop, tenant) = shop(tenet_url, shop_url).await;
        let id = product(&shop, tenant, Some(10)).await;
        let orders = shop.orders(tenant).unwrap();

        // The same product on two lines is booked as one quantity.
        let mut current = orders.insert(&order(&[(id, 2), (id, 1)])).await.unwrap();
        assert_eq!((10, 3), stock(&shop, tenant, id).await);

        for (status, expected) in [
            (OrderStatus::InProgress, (10, 3)),
            (OrderStatus::ReadyToShip, (10, 3)),
            (OrderStatus::Shipping, (7, 0)),
            (OrderStatus::Done, (7, 0)),
        ] {
            current.status = status;
            current = orders.update(&current).await.unwrap();
            assert_eq!(expected, stock(&shop, tenant, id).await, "after {status}");
        }
    })
    .await;
}

#[tokio::test]
async fn failed_shipping_changes_nothing() {
    test_harness(|tenet_url, shop_url| async move {
        let (shop, tenant) = shop(tenet_url, shop_url).await;
        let id = product(&shop, tenant, Some(5)).await;
        let orders = shop.orders(tenant).unwrap();

        let mut current = orders.insert(&order(&[(id, 3)])).await.unwrap();
        for status in [OrderStatus::InProgress, OrderStatus::ReadyToShip] {
            current.status = status;
            current = orders.update(&current).await.unwrap();
        }

        // Someone corrects the physical stock below the ordered quantity.
        let warehouse = shop.warehouse(tenant).unwrap();
        let mut item = warehouse.get_by_product_id(id).await.unwrap();
        item.in_stock = 2;
        warehouse.update_by_product_id(id, &item).await.unwrap();

        current.status = OrderStatus::Shipping;
        assert!(matches!(
            orders.update(&current).await,
            Err(ShopsterError::InsufficientStock { available: 2, .. })
        ));
        assert_eq!(
            OrderStatus::ReadyToShip,
            orders.get_by_id(current.id).await.unwrap().status
        );
        assert_eq!((2, 3), stock(&shop, tenant, id).await);
    })
    .await;
}

#[tokio::test]
async fn overselling_is_rejected_and_stores_nothing() {
    test_harness(|tenet_url, shop_url| async move {
        let (shop, tenant) = shop(tenet_url, shop_url).await;
        let plenty = product(&shop, tenant, Some(10)).await;
        let scarce = product(&shop, tenant, Some(1)).await;
        let unstocked = product(&shop, tenant, None).await;
        let orders = shop.orders(tenant).unwrap();

        for (items, short, left) in [
            (vec![(plenty, 1), (scarce, 5)], scarce, 1),
            (vec![(unstocked, 1)], unstocked, 0),
            (vec![(999_999, 1)], 999_999, 0),
        ] {
            match orders.insert(&order(&items)).await {
                Err(ShopsterError::InsufficientStock {
                    product_id,
                    available,
                }) => {
                    assert_eq!((short, left), (product_id, available));
                }
                other => panic!("expected InsufficientStock, got {:?}", other.map(|o| o.id)),
            }
        }

        assert!(orders.get_all().await.unwrap().is_empty());
        assert_eq!((10, 0), stock(&shop, tenant, plenty).await);
        assert!(
            shop.warehouse(tenant)
                .unwrap()
                .get_by_product_id(unstocked)
                .await
                .is_err()
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_one_of_many_parallel_orders_gets_the_last_item() {
    test_harness(|tenet_url, shop_url| async move {
        let (shop, tenant) = shop(tenet_url, shop_url).await;
        let id = product(&shop, tenant, Some(1)).await;

        let tasks: Vec<_> = (0..8)
            .map(|_| {
                let orders = shop.orders(tenant).unwrap();
                tokio::spawn(async move { orders.insert(&order(&[(id, 1)])).await.is_ok() })
            })
            .collect();
        let mut accepted = 0;
        for task in tasks {
            accepted += usize::from(task.await.unwrap());
        }

        assert_eq!(1, accepted);
        assert_eq!((1, 1), stock(&shop, tenant, id).await);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_cancel_and_remove_release_a_reservation_only_once() {
    test_harness(|tenet_url, shop_url| async move {
        let (shop, tenant) = shop(tenet_url, shop_url).await;
        let id = product(&shop, tenant, Some(100)).await;
        let orders = shop.orders(tenant).unwrap();
        orders.insert(&order(&[(id, 2)])).await.unwrap(); // must stay reserved

        for _ in 0..10 {
            let mut doomed = orders.insert(&order(&[(id, 2)])).await.unwrap();
            doomed.status = OrderStatus::Cancelled;
            let order_id = doomed.id;
            let (first, second) = tokio::join!(orders.update(&doomed), orders.update(&doomed));
            assert!(first.is_ok() && second.is_ok()); // repeating a status is a no-op
            assert_eq!((100, 2), stock(&shop, tenant, id).await);

            orders.remove(order_id).await.unwrap();
            let removed = orders.insert(&order(&[(id, 2)])).await.unwrap().id;
            let (first, second) = tokio::join!(orders.remove(removed), orders.remove(removed));
            assert_eq!(1, usize::from(first.is_ok()) + usize::from(second.is_ok()));
            assert_eq!((100, 2), stock(&shop, tenant, id).await);
        }
    })
    .await;
}

#[tokio::test]
async fn updating_with_a_stale_order_keeps_payment_data() {
    test_harness(|tenet_url, shop_url| async move {
        let (shop, tenant) = shop(tenet_url, shop_url).await;
        let id = product(&shop, tenant, Some(10)).await;
        let orders = shop.orders(tenant).unwrap();
        let inserted = orders.insert(&order(&[(id, 1)])).await.unwrap();
        let mut stale = orders.get_by_id(inserted.id).await.unwrap();

        orders
            .update_payment_status(inserted.id, PaymentStatus::Paid)
            .await
            .unwrap();
        let referenced = orders
            .set_payment_reference(inserted.id, Some("cs_test_1"))
            .await
            .unwrap();
        assert_eq!(Some("cs_test_1"), referenced.payment_reference.as_deref());

        stale.delivery_address = "New Street 2".to_string();
        let updated = orders.update(&stale).await.unwrap();

        assert_eq!("New Street 2", updated.delivery_address);
        assert_eq!(PaymentStatus::Paid, updated.payment_status);
        assert_eq!(Some("cs_test_1"), updated.payment_reference.as_deref());
        assert_eq!(referenced.created_at, updated.created_at);

        let cleared = orders
            .set_payment_reference(inserted.id, None)
            .await
            .unwrap();
        assert_eq!(None, cleared.payment_reference);
    })
    .await;
}
