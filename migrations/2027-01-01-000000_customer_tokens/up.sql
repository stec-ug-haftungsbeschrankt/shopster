-- One-time tokens for password reset and e-mail verification (only SHA-256 hashes).
CREATE TABLE customer_tokens (
    token_hash TEXT PRIMARY KEY,
    customer_id UUID NOT NULL REFERENCES customers (id) ON DELETE CASCADE,
    purpose TEXT NOT NULL CHECK (purpose IN ('password_reset', 'email_verification')),
    expires_at TIMESTAMP NOT NULL,
    used_at TIMESTAMP
);
CREATE INDEX customer_tokens_customer_id_idx ON customer_tokens (customer_id);

-- Reserved secret settings that were deleted and re-created as plain settings.
UPDATE settings SET is_secret = TRUE
WHERE lower(btrim(title)) IN ('stripe_secret_api_key', 'stripe_webhook_secret', 'sendgrid_api_key')
  AND NOT is_secret;
