-- Stop with a readable message if existing data needs a manual decision.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM customers GROUP BY lower(btrim(email)) HAVING count(*) > 1) THEN
        RAISE EXCEPTION 'Duplicate customer e-mail addresses (ignoring case and spaces): merge or delete them, then retry. See CHANGELOG 0.8.0.';
    END IF;
    IF EXISTS (SELECT 1 FROM coupons GROUP BY upper(btrim(code)) HAVING count(*) > 1) THEN
        RAISE EXCEPTION 'Duplicate coupon codes (ignoring case and spaces): rename or delete them, then retry. See CHANGELOG 0.8.0.';
    END IF;
END $$;

UPDATE customers SET email = lower(btrim(email)) WHERE email <> lower(btrim(email));
CREATE UNIQUE INDEX customers_email_lower_key ON customers (lower(email));

UPDATE coupons SET code = upper(btrim(code)) WHERE code <> upper(btrim(code));

-- One position per product and basket. Of existing duplicates the newest one is kept,
-- because adding a product again replaces its quantity.
DELETE FROM basketproducts older
USING basketproducts newer
WHERE older.basket_id = newer.basket_id
  AND older.product_id = newer.product_id
  AND older.id < newer.id;
CREATE UNIQUE INDEX basketproducts_basket_product_key ON basketproducts (basket_id, product_id);

-- NOT VALID: rows that already violate a rule do not block the upgrade. They are rejected
-- as soon as they are updated.
ALTER TABLE basketproducts
    ADD CONSTRAINT basketproducts_quantity_range CHECK (quantity > 0 AND quantity <= 1000000) NOT VALID;
ALTER TABLE order_items
    ADD CONSTRAINT order_items_quantity_range CHECK (quantity > 0 AND quantity <= 1000000) NOT VALID,
    ADD CONSTRAINT order_items_price_non_negative CHECK (price >= 0) NOT VALID;
ALTER TABLE products
    ADD CONSTRAINT products_price_non_negative CHECK (price >= 0) NOT VALID,
    ADD CONSTRAINT products_weight_non_negative CHECK (weight >= 0) NOT VALID;
ALTER TABLE coupons
    ADD CONSTRAINT coupons_one_discount CHECK (num_nonnulls(percent_off, amount_off) = 1) NOT VALID,
    ADD CONSTRAINT coupons_percent_range CHECK (percent_off BETWEEN 0 AND 100) NOT VALID,
    ADD CONSTRAINT coupons_amount_non_negative CHECK (amount_off >= 0) NOT VALID,
    ADD CONSTRAINT coupons_amount_currency CHECK (amount_off IS NULL OR currency IS NOT NULL) NOT VALID;

-- Foreign keys and the columns used to filter and sort.
CREATE INDEX order_items_order_id_idx ON order_items (order_id);
CREATE INDEX orders_customer_id_idx ON orders (customer_id);
CREATE INDEX orders_created_at_idx ON orders (created_at DESC, id DESC);
CREATE INDEX orders_status_created_at_idx ON orders (status, created_at DESC);
CREATE INDEX orders_payment_status_created_at_idx ON orders (payment_status, created_at DESC);
