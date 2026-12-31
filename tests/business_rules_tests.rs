//! Validation and business rules introduced in 0.8.0. Requires Docker.

mod common;

use chrono::{Duration, Utc};
use stec_shopster::customers::{Customer, CustomerProfile};
use stec_shopster::error::ShopsterError;
use stec_shopster::orders::{Order, OrderItemPrice, OrderItemSnapshot, OrderStatus, PaymentStatus};
use stec_shopster::products::{Price, Product, ProductSearchParams};
use stec_shopster::warehouse::WarehouseItem;
use stec_shopster::{DatabaseSelector, MAX_ITEM_QUANTITY, Shopster};
use stec_tenet::Storage;
use stec_tenet::password_hash_algorithm::PasswordHashAlgorithm;
use uuid::Uuid;

use crate::common::test_harness;

async fn shop(tenet_url: String, shop_url: String) -> (Shopster, Uuid) {
    let tenet = common::tenet(tenet_url).await;
    let tenant = tenet
        .create_tenant(format!("rules_{}", Uuid::new_v4().simple()))
        .await
        .unwrap();
    tenant
        .add_storage(&Storage::new_postgresql_database(shop_url, tenant.id))
        .await
        .unwrap();
    (Shopster::new(DatabaseSelector::new(tenet)), tenant.id)
}

fn assert_invalid<T>(result: Result<T, ShopsterError>) {
    match result {
        Err(ShopsterError::InvalidOperationError(_)) => {}
        Err(other) => panic!("expected InvalidOperationError, got {other:?}"),
        Ok(_) => panic!("expected InvalidOperationError, got Ok"),
    }
}

fn product(article: &str) -> Product {
    Product {
        id: 0,
        article_number: article.to_string(),
        gtin: String::new(),
        title: format!("Product {article}"),
        short_description: String::new(),
        description: String::new(),
        tags: Vec::new(),
        image_url: String::new(),
        additional_images: Vec::new(),
        price: Some(Price {
            amount: 100,
            currency: "EUR".to_string(),
        }),
        weight: 10,
        created_at: Utc::now().naive_utc(),
        updated_at: None,
    }
}

fn stock(product_id: i64, in_stock: i64) -> WarehouseItem {
    WarehouseItem {
        id: 0,
        product_id,
        in_stock,
        reserved: 0,
        low_stock_threshold: None,
        created_at: Utc::now().naive_utc(),
        updated_at: None,
    }
}

async fn stocked_product(shop: &Shopster, tenant: Uuid, article: &str) -> i64 {
    let id = shop
        .products(tenant)
        .unwrap()
        .insert(&product(article))
        .await
        .unwrap()
        .id;
    shop.warehouse(tenant)
        .unwrap()
        .insert(&stock(id, 100))
        .await
        .unwrap();
    id
}

fn item(product_id: i64, quantity: i64) -> OrderItemSnapshot {
    OrderItemSnapshot {
        id: 0,
        product_id,
        quantity,
        article_number: "A".to_string(),
        gtin: String::new(),
        title: "T".to_string(),
        short_description: String::new(),
        description: String::new(),
        tags: Vec::new(),
        title_image: String::new(),
        additional_images: Vec::new(),
        price: OrderItemPrice {
            amount: 100,
            currency: "EUR".to_string(),
        },
        weight: 10,
    }
}

fn order(items: Vec<OrderItemSnapshot>) -> Order {
    Order {
        id: 0,
        customer_id: None,
        status: OrderStatus::New,
        delivery_address: "Street 1".to_string(),
        billing_address: "Street 1".to_string(),
        items,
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

fn customer(email: &str, password: &str) -> Customer {
    Customer {
        id: Uuid::new_v4(),
        email: email.to_string(),
        email_verified: false,
        encryption_mode: PasswordHashAlgorithm::Argon2,
        password: password.to_string(),
        full_name: "Test Person".to_string(),
        created_at: Utc::now().naive_utc(),
        updated_at: None,
    }
}

// #75
#[tokio::test]
async fn updates_keep_created_at() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let id = stocked_product(&shop, tenant, "A-1").await;

        let products = shop.products(tenant).unwrap();
        let before = products.get(id).await.unwrap();
        let after = products.update(&before).await.unwrap();
        assert_eq!(before.created_at, after.created_at);

        let warehouse = shop.warehouse(tenant).unwrap();
        let before = warehouse.get_by_product_id(id).await.unwrap();
        let after = warehouse.update_by_product_id(id, &before).await.unwrap();
        assert_eq!(before.created_at, after.created_at);

        let orders = shop.orders(tenant).unwrap();
        let before = orders.insert(&order(vec![item(id, 1)])).await.unwrap();
        let after = orders.update(&before).await.unwrap();
        assert_eq!(before.created_at, after.created_at);
    })
    .await;
}

// #76
#[tokio::test]
async fn optional_fields_can_be_cleared_and_items_cannot_be_changed() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let id = stocked_product(&shop, tenant, "A-1").await;

        let warehouse = shop.warehouse(tenant).unwrap();
        let mut entry = warehouse.get_by_product_id(id).await.unwrap();
        entry.low_stock_threshold = Some(5);
        warehouse.update_by_product_id(id, &entry).await.unwrap();
        entry.low_stock_threshold = None;
        let cleared = warehouse.update_by_product_id(id, &entry).await.unwrap();
        assert_eq!(None, cleared.low_stock_threshold);

        let orders = shop.orders(tenant).unwrap();
        let mut new_order = order(vec![item(id, 2)]);
        new_order.contact_email = Some("guest@example.com".to_string());
        new_order.contact_name = Some("Guest".to_string());
        let mut stored = orders.insert(&new_order).await.unwrap();
        stored.contact_email = None;
        stored.contact_name = None;
        let cleared = orders.update(&stored).await.unwrap();
        assert_eq!((None, None), (cleared.contact_email, cleared.contact_name));

        stored.items[0].quantity = 3;
        stored.delivery_address = "Elsewhere".to_string();
        assert_invalid(orders.update(&stored).await);
        let unchanged = orders.get_by_id(stored.id).await.unwrap();
        assert_eq!(2, unchanged.items[0].quantity);
        assert_eq!("Street 1", unchanged.delivery_address);
    })
    .await;
}

// #77
#[tokio::test]
async fn invalid_orders_are_rejected_and_nothing_is_stored() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let id = stocked_product(&shop, tenant, "A-1").await;
        let orders = shop.orders(tenant).unwrap();

        let mut negative_price = item(id, 1);
        negative_price.price.amount = -1;
        let mut other_currency = item(id, 1);
        other_currency.price.currency = "USD".to_string();
        let mut bad_status = order(vec![item(id, 1)]);
        bad_status.status = OrderStatus::Done;
        let mut negative_total = order(vec![item(id, 1)]);
        negative_total.charged_total = Some(-5);

        for invalid in [
            order(Vec::new()),
            order(vec![item(id, -4)]),
            order(vec![item(id, 0)]),
            order(vec![item(id, MAX_ITEM_QUANTITY + 1)]),
            order(vec![negative_price]),
            order(vec![item(id, 1), other_currency]),
            bad_status,
            negative_total,
        ] {
            assert_invalid(orders.insert(&invalid).await);
        }

        let empty_basket = shop.baskets(tenant).unwrap().add_basket().await.unwrap();
        assert_invalid(
            orders
                .create_from_basket(
                    empty_basket,
                    "a".into(),
                    "b".into(),
                    None,
                    PaymentStatus::Pending,
                    None,
                    None,
                )
                .await,
        );

        assert!(orders.get_all().await.unwrap().is_empty());
        let entry = shop
            .warehouse(tenant)
            .unwrap()
            .get_by_product_id(id)
            .await
            .unwrap();
        assert_eq!(0, entry.reserved);
    })
    .await;
}

// #78, #80, #81
#[tokio::test]
async fn basket_rules() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let id = stocked_product(&shop, tenant, "A-1").await;
        let baskets = shop.baskets(tenant).unwrap();

        // Parallel adds end up in one position.
        let basket = baskets.add_basket().await.unwrap();
        let (a, b) = tokio::join!(
            baskets.add_product_to_basket(basket, id, 2),
            baskets.add_product_to_basket(basket, id, 2),
        );
        assert_eq!(a.unwrap(), b.unwrap());
        assert_eq!(
            1,
            baskets
                .get_products_from_basket(basket)
                .await
                .unwrap()
                .len()
        );

        assert_invalid(baskets.add_product_to_basket(basket, id, i64::MAX).await);

        // Merging a basket into itself must not delete it.
        assert_invalid(baskets.merge_baskets(basket, basket).await);
        assert_eq!(
            2,
            baskets.get_basket(basket).await.unwrap().products[0].quantity
        );

        // A merge adds up quantities and counts as activity.
        let source = baskets.add_basket().await.unwrap();
        baskets.add_product_to_basket(source, id, 3).await.unwrap();
        let before = baskets.get_basket(basket).await.unwrap().updated_at;
        baskets.merge_baskets(source, basket).await.unwrap();
        let merged = baskets.get_basket(basket).await.unwrap();
        assert_eq!(5, merged.products[0].quantity);
        assert!(merged.updated_at > before);
        assert!(baskets.get_basket(source).await.is_err());

        // Merging from or into a missing basket changes nothing.
        assert!(baskets.merge_baskets(basket, Uuid::new_v4()).await.is_err());
        assert!(baskets.merge_baskets(Uuid::new_v4(), basket).await.is_err());

        // A huge price is an error, not a panic or a wrapped number.
        let products = shop.products(tenant).unwrap();
        let mut expensive = products.get(id).await.unwrap();
        expensive.price = Some(Price {
            amount: i64::MAX,
            currency: "EUR".to_string(),
        });
        products.update(&expensive).await.unwrap();
        assert_invalid(baskets.calculate_basket_total(basket).await);
    })
    .await;
}

// #82, #83
#[tokio::test]
async fn coupons_are_validated_and_redeemed_atomically() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let coupons = shop.coupons(tenant).unwrap();
        let eur = || Some("EUR".to_string());
        let now = Utc::now().naive_utc();

        let invalid = [
            ("", Some(10), None, None, None, None, None),
            ("X", None, None, None, None, None, None),
            ("X", Some(10), Some(5), eur(), None, None, None),
            ("X", Some(250), None, None, None, None, None),
            ("X", Some(-1), None, None, None, None, None),
            ("X", None, Some(-5), eur(), None, None, None),
            ("X", None, Some(5), None, None, None, None),
            (
                "X",
                None,
                Some(5),
                Some("euro".to_string()),
                None,
                None,
                None,
            ),
            ("X", Some(10), None, None, None, None, Some(0)),
            (
                "X",
                Some(10),
                None,
                None,
                Some(now),
                Some(now - Duration::days(1)),
                None,
            ),
        ];
        for (code, percent, amount, currency, from, until, max) in invalid {
            assert_invalid(
                coupons
                    .insert(
                        code.to_string(),
                        percent,
                        amount,
                        currency,
                        from,
                        until,
                        max,
                    )
                    .await,
            );
        }

        let created = coupons
            .insert(
                " summer ".to_string(),
                Some(10),
                None,
                None,
                None,
                None,
                Some(3),
            )
            .await
            .unwrap();
        assert_eq!("SUMMER", created.code);
        assert!(coupons.find_by_code("Summer").await.unwrap().is_some());
        assert!(matches!(
            coupons
                .insert("Summer".to_string(), Some(5), None, None, None, None, None)
                .await,
            Err(ShopsterError::ConflictError(_))
        ));

        let results = tokio::join!(
            coupons.redeem("summer"),
            coupons.redeem("summer"),
            coupons.redeem("summer"),
            coupons.redeem("summer"),
            coupons.redeem("summer"),
        );
        let succeeded = [results.0, results.1, results.2, results.3, results.4]
            .into_iter()
            .filter(Result::is_ok)
            .count();
        assert_eq!(3, succeeded);
        assert_invalid(coupons.increment_use_count(created.id).await);
        assert_eq!(
            3,
            coupons
                .find_by_code("summer")
                .await
                .unwrap()
                .unwrap()
                .use_count
        );

        coupons
            .insert(
                "OLD".to_string(),
                Some(10),
                None,
                None,
                None,
                Some(now - Duration::days(1)),
                None,
            )
            .await
            .unwrap();
        assert_invalid(coupons.redeem("OLD").await);
        assert_invalid(coupons.redeem("UNKNOWN").await);
    })
    .await;
}

// #86, #87
#[tokio::test]
async fn emails_are_normalized_and_passwords_have_a_minimum_length() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let customers = shop.customers(tenant).unwrap();

        for password in ["", "short"] {
            assert_invalid(customers.insert(&customer("a@b.de", password)).await);
        }

        let created = customers
            .insert(&customer(" A@B.de ", "long enough"))
            .await
            .unwrap();
        assert_eq!("a@b.de", created.email);
        assert!(matches!(
            customers.insert(&customer("a@B.DE", "long enough")).await,
            Err(ShopsterError::ConflictError(_))
        ));
        customers
            .verify_email_password("A@b.de".to_string(), "long enough")
            .await
            .unwrap();
        assert_eq!(
            created.id,
            customers
                .find_by_email("A@B.DE".to_string())
                .await
                .unwrap()
                .id
        );

        assert_invalid(
            customers
                .change_password(created.id, "long enough", "short")
                .await,
        );
        assert_invalid(customers.reset_password("a@b.de".to_string(), "").await);
        customers
            .verify_email_password("a@b.de".to_string(), "long enough")
            .await
            .unwrap();

        let other = customers
            .insert(&customer("c@d.de", "long enough"))
            .await
            .unwrap();
        let taken = CustomerProfile {
            email: "A@B.DE".to_string(),
            email_verified: false,
            full_name: "x".to_string(),
        };
        assert!(matches!(
            customers.update(other.id, &taken).await,
            Err(ShopsterError::ConflictError(_))
        ));
    })
    .await;
}

// #94, #96
#[tokio::test]
async fn paid_orders_are_kept_and_payment_status_follows_rules() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let id = stocked_product(&shop, tenant, "A-1").await;
        let orders = shop.orders(tenant).unwrap();

        let mut paid = orders.insert(&order(vec![item(id, 1)])).await.unwrap();
        orders
            .update_payment_status(paid.id, PaymentStatus::Failed)
            .await
            .unwrap();
        orders
            .update_payment_status(paid.id, PaymentStatus::Pending)
            .await
            .unwrap();
        let first = orders
            .update_payment_status(paid.id, PaymentStatus::Paid)
            .await
            .unwrap();
        // A webhook delivered twice changes nothing.
        let second = orders
            .update_payment_status(paid.id, PaymentStatus::Paid)
            .await
            .unwrap();
        assert_eq!(first.updated_at, second.updated_at);

        // A late "failed" must not overwrite "paid".
        assert_invalid(
            orders
                .update_payment_status(paid.id, PaymentStatus::Failed)
                .await,
        );
        assert_invalid(
            orders
                .update_payment_status(paid.id, PaymentStatus::Pending)
                .await,
        );
        assert_invalid(orders.remove(paid.id).await);

        // Cancelling does not make a paid order deletable.
        paid.status = OrderStatus::Cancelled;
        orders.update(&paid).await.unwrap();
        assert_invalid(orders.remove(paid.id).await);

        orders
            .update_payment_status(paid.id, PaymentStatus::Refunded)
            .await
            .unwrap();
        assert_invalid(
            orders
                .update_payment_status(paid.id, PaymentStatus::Paid)
                .await,
        );
        assert_invalid(orders.remove(paid.id).await);

        // Unpaid and already being processed: kept as well.
        let mut processing = orders.insert(&order(vec![item(id, 1)])).await.unwrap();
        processing.status = OrderStatus::InProgress;
        orders.update(&processing).await.unwrap();
        assert_invalid(orders.remove(processing.id).await);
    })
    .await;
}

// #97, #98
#[tokio::test]
async fn product_and_stock_input_is_validated() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let products = shop.products(tenant).unwrap();

        let empty = products.insert(&product("A-1")).await.unwrap();
        let empty = products.get(empty.id).await.unwrap();
        assert!(empty.tags.is_empty() && empty.additional_images.is_empty());

        let mut pipe = product("A-2");
        pipe.tags = vec!["a|b".to_string()];
        let mut heavy = product("A-2");
        heavy.weight = 5_000_000_000;
        let mut light = product("A-2");
        light.weight = -1;
        let mut currency = product("A-2");
        currency.price = Some(Price {
            amount: 1,
            currency: "Euro".to_string(),
        });
        for invalid in [pipe, heavy, light, currency] {
            assert_invalid(products.insert(&invalid).await);
        }

        let warehouse = shop.warehouse(tenant).unwrap();
        assert_invalid(warehouse.insert(&stock(empty.id, -1)).await);
        warehouse.insert(&stock(empty.id, 10)).await.unwrap();
        warehouse.apply_reserved_delta(empty.id, 4).await.unwrap();

        // A stale item can neither reset the reservation nor move to another product.
        let mut stale = stock(empty.id + 1000, 20);
        stale.reserved = 0;
        let updated = warehouse
            .update_by_product_id(empty.id, &stale)
            .await
            .unwrap();
        assert_eq!(
            (empty.id, 20, 4),
            (updated.product_id, updated.in_stock, updated.reserved)
        );
        assert_invalid(
            warehouse
                .update_by_product_id(empty.id, &stock(empty.id, -1))
                .await,
        );
    })
    .await;
}

// #99
#[tokio::test]
async fn search_and_pagination_handle_wildcards_and_bounds() {
    test_harness(|tenet, url| async move {
        let (shop, tenant) = shop(tenet, url).await;
        let customers = shop.customers(tenant).unwrap();
        for name in ["100% Wool", "Under_score", "Plain"] {
            let mut new = customer(
                &format!("{}@example.com", Uuid::new_v4().simple()),
                "long enough",
            );
            new.full_name = name.to_string();
            customers.insert(&new).await.unwrap();
        }

        assert_eq!(1, customers.search_customers("%").await.unwrap().len());
        assert_eq!(1, customers.search_customers("_").await.unwrap().len());
        assert_eq!(1, customers.search_customers("wool").await.unwrap().len());

        assert_eq!(
            2,
            customers
                .get_customers_with_pagination(0, 2)
                .await
                .unwrap()
                .len()
        );
        assert_eq!(
            3,
            customers
                .get_customers_with_pagination(-7, i64::MAX)
                .await
                .unwrap()
                .len()
        );
        let mut ids = Vec::new();
        for page in 1..=3 {
            ids.extend(
                customers
                    .get_customers_with_pagination(page, 1)
                    .await
                    .unwrap()
                    .iter()
                    .map(|c| c.id),
            );
        }
        ids.sort();
        ids.dedup();
        assert_eq!(3, ids.len());

        let products = shop.products(tenant).unwrap();
        let mut tagged = product("A-1");
        tagged.tags = vec!["sale".to_string()];
        products.insert(&tagged).await.unwrap();
        for (query, tags) in [
            (Some("%".to_string()), vec![]),
            (None, vec!["s%".to_string()]),
        ] {
            let params = ProductSearchParams {
                query,
                tags,
                ..Default::default()
            };
            assert_eq!(0, products.search(params).await.unwrap().total);
        }
        let params = ProductSearchParams {
            tags: vec!["sale".to_string()],
            ..Default::default()
        };
        assert_eq!(1, products.search(params).await.unwrap().total);
    })
    .await;
}
