//! Leaves out what gives access: a name and password in an address, and tokens in its query.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

macro_rules! pattern {
    ($text:literal) => {{
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a valid pattern"));
        &PATTERN
    }};
}

/// `https://me:pw@host/path` → `https://host/path`, for every address in the text. JSON writes the slashes as `\/`.
pub(crate) fn without_credentials(text: String) -> String {
    if !text.contains('@') {
        return text;
    }
    match pattern!(r#"(:(?:\\?/){2})[^\s/?#'"`<>]*@"#).replace_all(&text, "$1") {
        Cow::Borrowed(_) => text,
        Cow::Owned(stripped) => stripped,
    }
}

/// The same for text that is one address, which curl also takes without `https://`.
pub(crate) fn address_without_credentials(address: String) -> String {
    let address = without_credentials(address);
    match pattern!(r"^(//)?[^\s/?#]*@").replace(&address, "$1") {
        Cow::Borrowed(_) => address,
        Cow::Owned(stripped) => stripped,
    }
}

/// `?page=2&token=abc` → `?page=2&token=***`, for every address in the text.
pub(crate) fn without_secret_values(text: &str) -> Cow<'_, str> {
    pattern!(
        r#"(?xi)
        ( [?&] (?: [\w.\-\[\]%]* (?: token | signature | passw | pwd | secret | credential | auth | jwt ) [\w.\-\[\]%]*
                 | (?: [\w.\-\[\]%]* (?: [_.\-\[] | %5B | %2D | api | access | private | license | client | app ) )?
                   (?: key | sig | pass ) (?: \] | %5D )?
              ) = )
        [^\s&\#'"`<>]+"#
    )
    .replace_all(text, "$1***")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_credentials_out_of_addresses() {
        for (text, expected) in [
            ("https://me:pw@api.test/a?b=c", "https://api.test/a?b=c"),
            ("https://me:p@ss@api.test", "https://api.test"),
            ("https://token@api.test", "https://api.test"),
            (
                "mysql://root:pw@db:3306/x and ftp://a:b@c",
                "mysql://db:3306/x and ftp://c",
            ),
            (
                r#"{"url":"https:\/\/me:pw@api.test\/a"}"#,
                r#"{"url":"https:\/\/api.test\/a"}"#,
            ),
            // No credentials in these.
            (
                "http://localhost:5173/@vite/client",
                "http://localhost:5173/@vite/client",
            ),
            ("https://api.test?mail=a@b.test", "https://api.test?mail=a@b.test"),
            (
                "Access denied for user 'db'@'web' at https://a.test",
                "Access denied for user 'db'@'web' at https://a.test",
            ),
        ] {
            assert_eq!(without_credentials(text.to_owned()), expected);
        }
        for (address, expected) in [
            ("me:pw@api.test/a", "api.test/a"),
            ("//me:pw@api.test/a", "//api.test/a"),
            ("https://me:pw@api.test/@a", "https://api.test/@a"),
            ("api.test/@a", "api.test/@a"),
        ] {
            assert_eq!(address_without_credentials(address.to_owned()), expected);
        }
    }

    #[test]
    fn masks_only_values_that_look_like_secrets() {
        for name in [
            "token",
            "access_token",
            "X-Amz-Signature",
            "password",
            "user[password]",
            "user%5Bpassword%5D",
            "apiKey",
            "api_key",
            "KEY",
            "sig",
            "client_secret",
        ] {
            let text = format!("GET /a?page=2&{name}=abc%20d&sort=x, or /b?{name}=e");
            let expected = format!("GET /a?page=2&{name}=***&sort=x, or /b?{name}=***");
            assert_eq!(without_secret_values(&text), expected);
        }
        for text in [
            "/a?keyword=x&monkey=y&page=3&design=z",
            "where token = 'abc'",
            "token=abc",
        ] {
            assert_eq!(without_secret_values(text), text);
        }
    }
}
