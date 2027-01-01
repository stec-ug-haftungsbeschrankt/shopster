use diesel::result::ConnectionError;
use diesel::{Connection, PgConnection, RunQueryDsl, sql_query};

use crate::error::ShopsterError;

pub mod dbbasket;
pub mod dbcoupon;
pub mod dbcustomer;
pub mod dbcustomertoken;
pub mod dborder;
pub mod dbpaymentattempt;
pub mod dbproduct;
pub mod dbsettings;
pub mod dbwarehouse;

/// Maximum identifier length accepted by PostgreSQL (`NAMEDATALEN - 1`).
const MAX_DATABASE_NAME_LEN: usize = 63;

/// A connection string split into the part needed to reach the *server* (no database
/// path) and the database name taken from the path.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ParsedDatabaseUrl {
    /// `scheme://userinfo@host:port` plus the original query string, if any.
    pub server_url: String,
    /// Validated database name (see [`validate_database_name`]).
    pub database_name: String,
}

/// Validates a database name that is about to be used as a SQL identifier.
///
/// Only ASCII letters, digits, `_` and `-` are accepted (1..=63 bytes). Anything else is
/// rejected instead of being escaped, so a hostile or malformed tenant connection string
/// can never smuggle SQL into `CREATE DATABASE` / `DROP DATABASE`.
pub(crate) fn validate_database_name(name: &str) -> Result<(), ShopsterError> {
    if name.is_empty() || name.len() > MAX_DATABASE_NAME_LEN {
        return Err(ShopsterError::InvalidOperationError(format!(
            "Invalid database name: must be 1-{} characters",
            MAX_DATABASE_NAME_LEN
        )));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(ShopsterError::InvalidOperationError(
            "Invalid database name: only letters, digits, '_' and '-' are allowed".to_string(),
        ));
    }
    Ok(())
}

/// Splits `postgres://user:password@host:port/database?options` into a server URL
/// (without the database) and a validated database name. A query string is kept on the
/// server URL and never leaks into the database name.
pub(crate) fn parse_database_url(db_url: &str) -> Result<ParsedDatabaseUrl, ShopsterError> {
    let invalid =
        |msg: &str| ShopsterError::InvalidOperationError(format!("Invalid database url: {}", msg));

    let (main, query) = match db_url.split_once('?') {
        Some((main, query)) => (main, Some(query)),
        None => (db_url, None),
    };

    let (scheme, rest) = main
        .split_once("://")
        .ok_or_else(|| invalid("missing scheme"))?;
    if scheme.is_empty() {
        return Err(invalid("missing scheme"));
    }

    // The database is the path after the last '/' of the authority part.
    let (authority, database_name) = rest
        .rsplit_once('/')
        .ok_or_else(|| invalid("missing database name"))?;
    if authority.is_empty() {
        return Err(invalid("missing host"));
    }
    validate_database_name(database_name)?;

    let mut server_url = format!("{}://{}", scheme, authority);
    if let Some(query) = query {
        server_url.push('?');
        server_url.push_str(query);
    }

    Ok(ParsedDatabaseUrl {
        server_url,
        database_name: database_name.to_string(),
    })
}

/// What is logged instead of a connection string that cannot be taken apart safely.
const UNPRINTABLE_CONNECTION_STRING: &str = "<connection string>";

/// Returns a description of `connection_string` that is safe to log.
///
/// This is an allow list: only host, port and database name are returned. User name,
/// password and all other options are dropped, and anything that cannot be parsed
/// unambiguously is replaced completely.
///
/// Handles URL style (`postgres://user:secret@host/db`) as well as libpq keyword style
/// (`host=x password='secret'`).
pub(crate) fn redact_connection_string(connection_string: &str) -> String {
    let redacted = match connection_string.split_once("://") {
        Some((scheme, rest)) => redact_url(scheme, rest),
        None => redact_keywords(connection_string),
    };
    redacted.unwrap_or_else(|| UNPRINTABLE_CONNECTION_STRING.to_string())
}

fn redact_url(scheme: &str, rest: &str) -> Option<String> {
    if !matches!(scheme, "postgres" | "postgresql") {
        return None;
    }
    // A password in the query may contain '@', so cut it off before looking for the end
    // of the user info.
    let lower = rest.to_ascii_lowercase();
    let end = ["?password=", "&password="]
        .iter()
        .filter_map(|key| lower.find(key))
        .min()
        .map_or(rest.len(), |at| rest[..at].find('?').unwrap_or(at));
    let rest = &rest[..end];
    // The password may contain '@', '/' and '?': the host starts after the last '@'.
    let location = rest.rsplit_once('@').map_or(rest, |(_, location)| location);
    let location = location.split('?').next().unwrap_or_default();
    let (authority, database) = match location.split_once('/') {
        Some((authority, database)) => (authority, Some(database)),
        None => (location, None),
    };

    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, Some(port)),
        _ => (authority, None),
    };
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_[]:%".contains(c));
    let port_ok = port.is_none_or(|p| p.parse::<u16>().is_ok());
    let database_ok = database.is_none_or(|d| d.is_empty() || validate_database_name(d).is_ok());

    (host_ok && port_ok && database_ok).then(|| format!("{scheme}://{location}"))
}

fn redact_keywords(connection_string: &str) -> Option<String> {
    let mut chars = connection_string.chars().peekable();
    let mut kept = Vec::new();

    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            break;
        }
        let mut key = String::new();
        while let Some(c) = chars.next_if(|c| *c != '=' && !c.is_whitespace()) {
            key.push(c);
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        chars.next_if_eq(&'=')?;
        while chars.next_if(|c| c.is_whitespace()).is_some() {}

        // Values may be quoted with '...'; a backslash escapes the next character.
        let quoted = chars.next_if_eq(&'\'').is_some();
        let mut value = String::new();
        let mut closed = !quoted;
        while let Some(c) = chars.next() {
            match c {
                '\\' => value.push(chars.next()?),
                '\'' if quoted => {
                    closed = true;
                    break;
                }
                c if !quoted && c.is_whitespace() => break,
                c => value.push(c),
            }
        }
        if !closed {
            return None;
        }

        if matches!(key.as_str(), "host" | "hostaddr" | "port" | "dbname") {
            kept.push(format!("{key}={value}"));
        }
    }

    (!kept.is_empty()).then(|| kept.join(" "))
}

pub struct DatabaseHelper;

impl ParsedDatabaseUrl {
    /// URL of the `postgres` maintenance database on the same server. Without a database
    /// name libpq would use the user name, which need not exist as a database.
    fn maintenance_url(&self) -> String {
        match self.server_url.split_once('?') {
            Some((server, query)) => format!("{server}/postgres?{query}"),
            None => format!("{}/postgres", self.server_url),
        }
    }
}

impl DatabaseHelper {
    /// Creates the database named in the connection string.
    ///
    /// database url format: postgres://user:password@host:port/database
    pub fn create_database(db_url: &str) -> Result<(), ShopsterError> {
        let parsed = parse_database_url(db_url)?;
        let mut conn = PgConnection::establish(&parsed.maintenance_url())
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;
        // The name was validated above; quoting is defence in depth.
        sql_query(format!("CREATE DATABASE \"{}\";", parsed.database_name)).execute(&mut conn)?;
        Ok(())
    }

    /// Returns `Ok(true)` if the database can be connected to, `Ok(false)` if the server
    /// reports that it does not exist, and `Err` for every other failure (server
    /// unreachable, bad credentials, ...). Those must not be mistaken for "missing".
    ///
    /// database url format: postgres://user:password@host:port/database
    pub fn is_database_exists(db_url: &str) -> Result<bool, ShopsterError> {
        match PgConnection::establish(db_url) {
            Ok(_) => Ok(true),
            Err(ConnectionError::BadConnection(message))
                if is_missing_database_message(&message) =>
            {
                Ok(false)
            }
            Err(e) => Err(ShopsterError::DatabaseConnectionError(e.to_string())),
        }
    }

    /// Drops the database named in the connection string.
    ///
    /// database url format: postgres://user:password@host:port/database
    #[allow(dead_code)]
    pub fn drop_database(db_url: &str) -> Result<(), ShopsterError> {
        let parsed = parse_database_url(db_url)?;
        let mut conn = PgConnection::establish(&parsed.maintenance_url())
            .map_err(|e| ShopsterError::DatabaseConnectionError(e.to_string()))?;
        sql_query(format!("DROP DATABASE \"{}\";", parsed.database_name)).execute(&mut conn)?;
        Ok(())
    }
}

/// libpq reports a missing database as `database "name" does not exist` (SQLSTATE 3D000).
/// A missing *role* produces `role "name" does not exist`, which must not match.
fn is_missing_database_message(message: &str) -> bool {
    message.contains("database \"") && message.contains("does not exist")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_url() {
        let parsed = parse_database_url("postgres://user:pw@localhost:5432/shop_db").unwrap();
        assert_eq!(parsed.server_url, "postgres://user:pw@localhost:5432");
        assert_eq!(parsed.database_name, "shop_db");
    }

    #[test]
    fn query_string_is_not_part_of_database_name() {
        let parsed = parse_database_url("postgres://u:p@h/shop?sslmode=require").unwrap();
        assert_eq!(parsed.database_name, "shop");
        assert_eq!(parsed.server_url, "postgres://u:p@h?sslmode=require");
    }

    #[test]
    fn server_statements_run_in_the_maintenance_database() {
        let plain = parse_database_url("postgres://u:p@h/shop").unwrap();
        assert_eq!(plain.maintenance_url(), "postgres://u:p@h/postgres");
        let query = parse_database_url("postgres://u:p@h/shop?sslmode=require").unwrap();
        assert_eq!(
            query.maintenance_url(),
            "postgres://u:p@h/postgres?sslmode=require"
        );
    }

    #[test]
    fn rejects_malformed_urls_without_panicking() {
        for url in [
            "",
            "shop_db",
            "postgres://",
            "postgres://host",
            "postgres:///db",
            "://h/db",
            "postgres://h/",
        ] {
            assert!(
                parse_database_url(url).is_err(),
                "{url:?} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_injection_attempts_in_database_name() {
        for name in [
            "x\"; DROP DATABASE postgres; --",
            "a b",
            "db;drop",
            "quo\"te",
            "semi;colon",
            "ünïcode",
            "",
        ] {
            assert!(
                validate_database_name(name).is_err(),
                "{name:?} should be rejected"
            );
        }
        assert!(parse_database_url("postgres://h/x\"; DROP DATABASE postgres; --").is_err());
        assert!(validate_database_name(&"a".repeat(64)).is_err());
    }

    #[test]
    fn accepts_reasonable_database_names() {
        for name in ["shop", "stec_shopster_test_1a2b", "tenant-42", "A_b-9"] {
            assert!(
                validate_database_name(name).is_ok(),
                "{name:?} should be accepted"
            );
        }
        assert!(validate_database_name(&"a".repeat(63)).is_ok());
    }

    #[test]
    fn create_and_drop_reject_invalid_input_before_connecting() {
        assert!(matches!(
            DatabaseHelper::create_database("garbage"),
            Err(ShopsterError::InvalidOperationError(_))
        ));
        assert!(matches!(
            DatabaseHelper::drop_database("postgres://h/bad;name"),
            Err(ShopsterError::InvalidOperationError(_))
        ));
    }

    #[test]
    fn missing_database_is_distinguished_from_missing_role() {
        assert!(is_missing_database_message(
            "FATAL:  database \"nope\" does not exist\n"
        ));
        assert!(!is_missing_database_message(
            "FATAL:  role \"nope\" does not exist\n"
        ));
        assert!(!is_missing_database_message("connection refused"));
    }

    #[test]
    fn only_host_port_and_database_are_logged() {
        assert_eq!(
            redact_connection_string(
                "postgres://admin:s3cret@db.internal:5432/shop?sslmode=require"
            ),
            "postgres://db.internal:5432/shop"
        );
        assert_eq!(
            redact_connection_string("postgres://localhost/shop"),
            "postgres://localhost/shop"
        );
        assert_eq!(
            redact_connection_string("postgresql://u:p@[::1]:5432/shop"),
            "postgresql://[::1]:5432/shop"
        );
    }

    #[test]
    fn redacts_url_passwords_with_special_characters() {
        for url in [
            "postgres://admin:p@ss:w/rd@db.internal/shop",
            "postgres://u:pa?ss@db.internal/shop",
            "postgres://admin@db.internal/shop?sslmode=require&password=hunter2",
            "postgres://admin@db.internal/shop?password=hun@ter2",
        ] {
            assert_eq!(
                redact_connection_string(url),
                "postgres://db.internal/shop",
                "{url}"
            );
        }
    }

    #[test]
    fn redacts_keyword_style_connection_strings() {
        for input in [
            "host=db user=admin password=hunter2 dbname=shop",
            "host=db password = hunter2 dbname=shop",
            "host=db password='top secret value' dbname=shop",
            r"host=db password='top \' secret value' dbname=shop",
            r"host=db password=top\ secret dbname=shop",
        ] {
            assert_eq!(
                redact_connection_string(input),
                "host=db dbname=shop",
                "{input}"
            );
        }
    }

    #[test]
    fn ambiguous_input_is_replaced_completely() {
        for input in [
            "host=db password='unterminated secret",
            "password=secret",
            "secret",
            "postgres://u:secret",
            "postgres://u:pa?password=x@db/shop",
            "mysql://u:secret@db/shop",
        ] {
            assert_eq!(
                redact_connection_string(input),
                UNPRINTABLE_CONNECTION_STRING,
                "{input}"
            );
        }
    }

    #[test]
    fn redaction_never_panics_on_odd_input() {
        for input in [
            "",
            "://",
            "postgres://@",
            "postgres://:@/?&=",
            "no-url-at-all",
        ] {
            let _ = redact_connection_string(input);
        }
    }
}
