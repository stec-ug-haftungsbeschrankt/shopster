DROP INDEX orders_payment_status_created_at_idx;
DROP INDEX orders_status_created_at_idx;
DROP INDEX orders_created_at_idx;
DROP INDEX orders_customer_id_idx;
DROP INDEX order_items_order_id_idx;

ALTER TABLE coupons
    DROP CONSTRAINT coupons_one_discount,
    DROP CONSTRAINT coupons_percent_range,
    DROP CONSTRAINT coupons_amount_non_negative,
    DROP CONSTRAINT coupons_amount_currency;
ALTER TABLE products
    DROP CONSTRAINT products_price_non_negative,
    DROP CONSTRAINT products_weight_non_negative;
ALTER TABLE order_items
    DROP CONSTRAINT order_items_quantity_range,
    DROP CONSTRAINT order_items_price_non_negative;
ALTER TABLE basketproducts DROP CONSTRAINT basketproducts_quantity_range;

DROP INDEX basketproducts_basket_product_key;
DROP INDEX customers_email_lower_key;
-- Normalized e-mail addresses, coupon codes and merged basket positions are not restored.
