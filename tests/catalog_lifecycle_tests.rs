//! The life of products and baskets: lookups, changes, sorting and expiry.

mod common;

use crate::common::test_harness;
use chrono::{Duration, Utc};
use stec_shopster::error::ShopsterError;
use stec_shopster::products::{Price, Product, ProductSearchParams, ProductSort};
use stec_shopster::{DatabaseSelector, Shopster};
use stec_tenet::Storage;

fn product(article: &str, title: &str, amount: i64, currency: &str) -> Product {
    Product {
        id: 0,
        article_number: article.to_string(),
        gtin: format!("gtin-{article}"),
        title: title.to_string(),
        short_description: String::new(),
        description: String::new(),
        image_url: String::new(),
        additional_images: Vec::new(),
        price: Some(Price {
            amount,
            currency: currency.to_string(),
        }),
        weight: 1,
        tags: vec!["ring".to_string()],
        created_at: Utc::now().naive_utc(),
        updated_at: None,
    }
}

#[tokio::test]
async fn products_can_be_looked_up_changed_sorted_and_removed() {
    test_harness(
        |tenet_connection_string, shopster_connection_string| async move {
            let tenet = common::tenet(tenet_connection_string).await;
            let tenant = tenet.create_tenant("catalog".to_string()).await.unwrap();
            let storage = Storage::new_postgresql_database(shopster_connection_string, tenant.id);
            tenant.add_storage(&storage).await.unwrap();
            let shopster = Shopster::new(DatabaseSelector::new(tenet));
            let products = shopster.products(tenant.id).unwrap();

            let first = products
                .insert(&product("A-1", "Beta", 300, "EUR"))
                .await
                .unwrap();
            let second = products
                .insert(&product("A-2", "Alpha", 500, "EUR"))
                .await
                .unwrap();
            products
                .insert(&product("A-3", "Gamma", 100, "EUR"))
                .await
                .unwrap();

            assert_eq!(products.get(first.id).await.unwrap().title, "Beta");
            let by_article = products.find_by_article_number("A-2").await.unwrap();
            assert_eq!(by_article.map(|p| p.id), Some(second.id));
            let by_gtin = products.find_by_gtin("gtin-A-1").await.unwrap();
            assert_eq!(by_gtin.map(|p| p.id), Some(first.id));
            assert!(
                products
                    .find_by_article_number("none")
                    .await
                    .unwrap()
                    .is_none()
            );
            assert!(products.find_by_gtin("none").await.unwrap().is_none());

            // Article number and GTIN stay unique.
            let mut copy = product("A-1", "Copy", 1, "EUR");
            copy.gtin = "other".to_string();
            let error = products.insert(&copy).await.unwrap_err();
            assert!(
                matches!(&error, ShopsterError::ConflictError(m) if m.contains("Article")),
                "{error}"
            );
            let mut changed = second.clone();
            changed.gtin = first.gtin.clone();
            let error = products.update(&changed).await.unwrap_err();
            assert!(
                matches!(&error, ShopsterError::ConflictError(m) if m.contains("GTIN")),
                "{error}"
            );

            for (sort, expected) in [
                (ProductSort::TitleAsc, ["Alpha", "Beta", "Gamma"]),
                (ProductSort::TitleDesc, ["Gamma", "Beta", "Alpha"]),
                (ProductSort::PriceAsc, ["Gamma", "Beta", "Alpha"]),
                (ProductSort::PriceDesc, ["Alpha", "Beta", "Gamma"]),
                (ProductSort::CreatedAtDesc, ["Gamma", "Alpha", "Beta"]),
            ] {
                let page = products
                    .search(ProductSearchParams {
                        tags: vec!["ring".to_string()],
                        sort,
                        offset: -1,
                        ..Default::default()
                    })
                    .await
                    .unwrap();
                let titles: Vec<&str> = page.items.iter().map(|p| p.title.as_str()).collect();
                assert_eq!(titles, expected, "{sort:?}");
                assert_eq!(page.total, 3);
            }

            let mut renamed = first.clone();
            renamed.title = "Delta".to_string();
            assert_eq!(products.update(&renamed).await.unwrap().title, "Delta");
            assert_eq!(products.get_all().await.unwrap().len(), 3);
            assert!(products.remove(first.id).await.unwrap());
            assert!(!products.remove(first.id).await.unwrap());
            assert!(products.get(first.id).await.is_err());
        },
    )
    .await;
}

#[tokio::test]
async fn baskets_reject_foreign_positions_and_expire() {
    test_harness(
        |tenet_connection_string, shopster_connection_string| async move {
            let tenet = common::tenet(tenet_connection_string).await;
            let tenant = tenet.create_tenant("baskets".to_string()).await.unwrap();
            let storage = Storage::new_postgresql_database(shopster_connection_string, tenant.id);
            tenant.add_storage(&storage).await.unwrap();
            let shopster = Shopster::new(DatabaseSelector::new(tenet));
            let products = shopster.products(tenant.id).unwrap();
            let baskets = shopster.baskets(tenant.id).unwrap();
            let euro = products
                .insert(&product("B-1", "Euro", 100, "EUR"))
                .await
                .unwrap();
            let dollar = products
                .insert(&product("B-2", "Dollar", 100, "USD"))
                .await
                .unwrap();

            let mine = baskets.add_basket().await.unwrap();
            let other = baskets.add_basket().await.unwrap();
            let position = baskets
                .add_product_to_basket(mine, euro.id, 1)
                .await
                .unwrap();

            // A position can only be changed through its own basket.
            assert!(matches!(
                baskets.update_product_quantity(other, position, 2).await,
                Err(ShopsterError::InvalidOperationError(_))
            ));
            assert!(matches!(
                baskets.remove_product_from_basket(other, position).await,
                Err(ShopsterError::InvalidOperationError(_))
            ));

            baskets
                .add_product_to_basket(mine, dollar.id, 1)
                .await
                .unwrap();
            assert!(matches!(
                baskets.calculate_basket_total(mine).await,
                Err(ShopsterError::InvalidOperationError(_))
            ));

            // Fresh baskets stay, idle ones are removed with their positions.
            assert_eq!(
                baskets.delete_older_than(Duration::days(1)).await.unwrap(),
                0
            );
            assert_eq!(
                baskets
                    .delete_older_than(Duration::seconds(-60))
                    .await
                    .unwrap(),
                2
            );
            assert!(baskets.get_basket(mine).await.is_err());
        },
    )
    .await;
}
