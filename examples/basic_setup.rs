//! Basic setup example showing how to initialize Shopster.

use stec_shopster::{DatabaseSelector, Shopster};
use stec_tenet::{EncryptionKey, Tenet};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    simple_logger::init_with_env().ok();

    let tenet_db = "postgres://postgres:postgres@localhost/tenet_db";
    let shopster_db = "postgres://postgres:postgres@localhost/shopster_db";

    // 64 hex digits, e.g. from `openssl rand -hex 32`. Keep it: without it the stored
    // connection strings are lost.
    let key = EncryptionKey::from_hex(&std::env::var("TENET_KEY")?)?;
    let tenet = Tenet::try_new_with_key(tenet_db.to_string(), key).await?;
    let db_selector = DatabaseSelector::new(tenet);

    let default_tenant_id = db_selector.add_default(shopster_db.to_string()).await?;
    println!("Default tenant created with ID: {}", default_tenant_id);

    let shopster = Shopster::new(db_selector);
    println!("Shopster initialized");

    let customers = shopster.customers(default_tenant_id)?;
    let count = customers.count_customers().await?;
    println!("Total customers: {}", count);

    let products = shopster.products(default_tenant_id)?;
    let products_list = products.get_all().await?;
    println!("Total products: {}", products_list.len());

    Ok(())
}
