//! Input rules shared by the domain modules.

use crate::error::ShopsterError;

/// Largest quantity accepted for one basket or order position.
pub const MAX_ITEM_QUANTITY: i64 = 1_000_000;

/// Largest number of rows returned by one paginated call.
pub const MAX_PAGE_SIZE: i64 = 200;

/// Page size used when the caller passes a limit of zero or less.
pub const DEFAULT_PAGE_SIZE: i64 = 50;

/// Shortest password accepted when one is set (in characters).
pub const MIN_PASSWORD_LENGTH: usize = 8;

/// Longest password accepted when one is set (in characters).
pub const MAX_PASSWORD_LENGTH: usize = 128;

pub(crate) fn invalid(message: impl Into<String>) -> ShopsterError {
    ShopsterError::InvalidOperationError(message.into())
}

pub(crate) fn validate_quantity(quantity: i64) -> Result<(), ShopsterError> {
    if quantity <= 0 {
        return Err(invalid("Quantity must be positive"));
    }
    if quantity > MAX_ITEM_QUANTITY {
        return Err(invalid(format!(
            "Quantity must not exceed {MAX_ITEM_QUANTITY}"
        )));
    }
    Ok(())
}

pub(crate) fn validate_non_negative(value: i64, field: &str) -> Result<(), ShopsterError> {
    if value < 0 {
        return Err(invalid(format!("{field} cannot be negative")));
    }
    Ok(())
}

/// Checks the shape of an ISO 4217 code (three upper case ASCII letters), not whether the
/// code is actually assigned.
pub(crate) fn validate_currency(currency: &str) -> Result<(), ShopsterError> {
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(invalid(format!("Invalid currency code: {currency:?}")));
    }
    Ok(())
}

/// Weight is stored as a 32 bit integer; larger values must not be truncated.
pub(crate) fn validate_weight(weight: i64) -> Result<i32, ShopsterError> {
    validate_non_negative(weight, "Weight")?;
    i32::try_from(weight).map_err(|_| invalid("Weight is too large"))
}

/// Tags and image paths are stored joined with `|`, so the values must not contain it.
pub(crate) fn validate_list_values(values: &[String], field: &str) -> Result<(), ShopsterError> {
    if values.iter().any(|value| value.contains('|')) {
        return Err(invalid(format!("{field} must not contain '|'")));
    }
    Ok(())
}

/// Splits a `|` joined column; empty elements are dropped so an empty list stays empty.
pub(crate) fn split_list(joined: &str) -> Vec<String> {
    joined
        .split('|')
        .filter(|v| !v.is_empty())
        .map(String::from)
        .collect()
}

pub(crate) fn validate_password(password: &str) -> Result<(), ShopsterError> {
    let length = password.chars().count();
    if !(MIN_PASSWORD_LENGTH..=MAX_PASSWORD_LENGTH).contains(&length) {
        return Err(invalid(format!(
            "Password must be {MIN_PASSWORD_LENGTH} to {MAX_PASSWORD_LENGTH} characters long"
        )));
    }
    Ok(())
}

/// E-mail addresses are compared and stored trimmed and in lower case.
pub(crate) fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// A plausibility check for a normalized address, not a full RFC 5322 parser.
pub(crate) fn is_valid_email(email: &str) -> bool {
    if email.len() > 254 || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && domain.split('.').all(|label| !label.is_empty())
}

/// Escapes the `LIKE` wildcards so that user input is matched literally.
pub(crate) fn escape_like(term: &str) -> String {
    term.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub(crate) fn clamp_limit(limit: i64) -> i64 {
    if limit <= 0 {
        DEFAULT_PAGE_SIZE
    } else {
        limit.min(MAX_PAGE_SIZE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantities_are_bounded() {
        assert!(validate_quantity(1).is_ok());
        assert!(validate_quantity(MAX_ITEM_QUANTITY).is_ok());
        for quantity in [i64::MIN, -1, 0, MAX_ITEM_QUANTITY + 1, i64::MAX] {
            assert!(validate_quantity(quantity).is_err(), "{quantity}");
        }
    }

    #[test]
    fn currency_must_look_like_iso_4217() {
        assert!(validate_currency("EUR").is_ok());
        for currency in ["", "eur", "EURO", "E1R", "€"] {
            assert!(validate_currency(currency).is_err(), "{currency:?}");
        }
    }

    #[test]
    fn weight_is_never_truncated() {
        assert_eq!(validate_weight(0).unwrap(), 0);
        assert!(validate_weight(-1).is_err());
        assert!(validate_weight(5_000_000_000).is_err());
    }

    #[test]
    fn empty_lists_roundtrip() {
        assert!(split_list("").is_empty());
        assert_eq!(split_list("a|b"), vec!["a", "b"]);
        assert!(validate_list_values(&["a|b".to_string()], "Tags").is_err());
    }

    #[test]
    fn password_length_counts_characters() {
        assert!(validate_password("").is_err());
        assert!(validate_password("1234567").is_err());
        assert!(validate_password("ääääääää").is_ok());
        assert!(validate_password(&"a".repeat(128)).is_ok());
        assert!(validate_password(&"a".repeat(129)).is_err());
    }

    #[test]
    fn emails_are_normalized_and_checked() {
        assert_eq!(normalize_email("  A.B@Example.DE "), "a.b@example.de");
        assert!(is_valid_email("a.b@example.de"));
        for email in [
            "", "a", "@b.de", "a@b", "a@.de", "a@b..de", "a@b.de.", "a@@b.de", "a@c@b.de",
            "a b@c.de",
        ] {
            assert!(!is_valid_email(email), "{email:?}");
        }
    }

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(escape_like(r"50%_\"), r"50\%\_\\");
    }

    #[test]
    fn page_sizes_are_clamped() {
        assert_eq!(clamp_limit(0), DEFAULT_PAGE_SIZE);
        assert_eq!(clamp_limit(-5), DEFAULT_PAGE_SIZE);
        assert_eq!(clamp_limit(10), 10);
        assert_eq!(clamp_limit(i64::MAX), MAX_PAGE_SIZE);
    }
}
