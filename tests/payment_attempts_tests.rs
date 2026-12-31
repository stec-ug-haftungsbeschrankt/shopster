mod common;

use crate::common::test_harness;
use stec_shopster::{DatabaseSelector, Shopster};
use stec_tenet::Storage;
use uuid::Uuid;

#[tokio::test]
async fn payment_attempts_are_recorded_once_and_listed_newest_first() {
    test_harness(
        |tenet_connection_string, shopster_connection_string| async move {
            let tenet = common::tenet(tenet_connection_string).await;
            let tenant = tenet
                .create_tenant("payment_attempts".to_string())
                .await
                .unwrap();
            let storage = Storage::new_postgresql_database(shopster_connection_string, tenant.id);
            tenant.add_storage(&storage).await.unwrap();
            let shopster = Shopster::new(DatabaseSelector::new(tenet));
            let attempts = shopster.payment_attempts(tenant.id).unwrap();

            assert!(attempts.get_all().await.unwrap().is_empty());
            assert!(
                attempts
                    .find_by_payment_intent_id("pi_1")
                    .await
                    .unwrap()
                    .is_none()
            );

            let basket = Uuid::new_v4();
            let first = attempts
                .insert(
                    "pi_1".into(),
                    "card_declined".into(),
                    Some(basket),
                    1234,
                    "EUR".into(),
                )
                .await
                .unwrap()
                .unwrap();
            // A re-delivered webhook changes nothing.
            let again = attempts
                .insert("pi_1".into(), "other".into(), None, 1, "EUR".into())
                .await
                .unwrap();
            assert!(again.is_none());
            attempts
                .insert(
                    "pi_2".into(),
                    "expired_card".into(),
                    None,
                    500,
                    "EUR".into(),
                )
                .await
                .unwrap()
                .unwrap();

            let found = attempts
                .find_by_payment_intent_id("pi_1")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(found.id, first.id);
            assert_eq!(found.reason, "card_declined");
            assert_eq!(found.basket_id, Some(basket));
            assert_eq!((found.amount, found.currency.as_str()), (1234, "EUR"));
            assert!(found.created_at >= first.created_at - chrono::Duration::milliseconds(1));

            let all = attempts.get_all().await.unwrap();
            let intents: Vec<_> = all.iter().map(|a| a.payment_intent_id.as_str()).collect();
            assert_eq!(intents, ["pi_2", "pi_1"]);
        },
    )
    .await;
}
