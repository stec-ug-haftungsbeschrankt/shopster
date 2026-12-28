-- NOT VALID: enforced for every new write, but does not abort the migration on
-- tenants that already contain inconsistent rows. After cleaning those up run
-- ALTER TABLE warehouse VALIDATE CONSTRAINT <name>;
ALTER TABLE warehouse ADD CONSTRAINT warehouse_in_stock_non_negative CHECK (in_stock >= 0) NOT VALID;
ALTER TABLE warehouse ADD CONSTRAINT warehouse_reserved_non_negative CHECK (reserved >= 0) NOT VALID;
