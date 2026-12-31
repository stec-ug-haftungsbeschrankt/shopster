DELETE FROM settings WHERE title IN (
    'shop_url', 'shop_title', 'logo_url', 'language', 'data_path', 'vat', 'currency',
    'stripe_secret_api_key', 'stripe_public_api_key', 'email_sender', 'email_name',
    'sendgrid_api_key'
);
