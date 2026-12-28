//! Leaves out what gives access: a name and password in an address, and in prompts all that looks like a secret.
//!
//! A secret can be written in many ways: `token=x`, `token%3Dx`, `&amp;token=x`, `\u0026token=x`, or several of those
//! in each other. So everything here looks at the text as it is and at each level of it decoded, and takes the same
//! places out of the text itself.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

macro_rules! pattern {
    ($text:literal) => {{
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a valid pattern"));
        &PATTERN
    }};
}

const MASK: &str = "***";

/// `https://me:pw@host/path` → `https://host/path`, for every address in the text.
pub(crate) fn without_credentials(text: String) -> String {
    // Nearly every text of a trace ends here.
    if !(text.contains('@') || text.contains("40") || text.contains("64;")) {
        return text;
    }
    match replaced(&text, credentials, "") {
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

/// For a prompt, which leaves this Mac: `?page=2&token=abc` → `?page=2&token=***`. Rather one value too many than one too
/// few.
pub(crate) fn masked(text: &str) -> Cow<'_, str> {
    let find = |text: &str| [named_values(text), known_forms(text), parts_of_paths(text)].concat();
    replaced(text, find, MASK)
}

pub(crate) fn has_mask(text: &str) -> bool {
    text.contains(MASK)
}

// ---------------------------------------------------------------- decoding

/// A text, and for each byte of it (and its end) where that is in the text it was decoded from.
struct Decoded {
    text: String,
    from: Vec<usize>,
}

/// Puts `with` in the place of what `find` sees in the text, at any level of encoding.
fn replaced<'a>(text: &'a str, find: impl Fn(&str) -> Vec<Range<usize>>, with: &str) -> Cow<'a, str> {
    let mut found = find(text);
    for Decoded { text, from } in levels(text) {
        found.extend(find(&text).into_iter().map(|place| from[place.start]..from[place.end]));
    }
    if found.is_empty() {
        return Cow::Borrowed(text);
    }
    found.sort_by_key(|place| place.start);
    let (mut out, mut end) = (String::new(), 0);
    for (i, place) in found.iter().enumerate() {
        if i == 0 || place.start > end {
            out += &text[end..place.start];
            out += with;
        }
        end = end.max(place.end);
    }
    Cow::Owned(out + &text[end..])
}

/// The text decoded once, twice and so on, until nothing in it is encoded any more. Nobody goes deeper than this.
fn levels(text: &str) -> impl Iterator<Item = Decoded> {
    const DEEPEST: usize = 6;
    let as_it_is: Vec<usize> = (0..=text.len()).collect();
    std::iter::successors(decoded(text, &as_it_is), |level| decoded(&level.text, &level.from)).take(DEEPEST)
}

/// One level: percent, HTML and what JSON and JavaScript do. Only ASCII, because a secret is found by that.
fn decoded(text: &str, from: &[usize]) -> Option<Decoded> {
    let encoded = pattern!(
        r#"(?xi) % ([0-7][0-9a-f]) | \\u00 ([0-7][0-9a-f]) | \\x ([0-7][0-9a-f]) | &\#x 0* ([0-7]?[0-9a-f]) ;
        | &\# 0* (\d{1,3}) ; | & (amp|quot|apos|lt|gt|colon|sol|commat|equals|quest|num) ; | \\ ([/"'\\])"#
    );
    let mut out = Decoded {
        text: String::new(),
        from: Vec::new(),
    };
    let mut end = 0;
    for found in encoded.captures_iter(text) {
        let whole = found.get(0).expect("the whole match");
        let hex = (1..=4)
            .find_map(|i| found.get(i))
            .map(|hex| u8::from_str_radix(hex.as_str(), 16));
        let letter = match (hex, found.get(5), found.get(6), found.get(7)) {
            (Some(hex), ..) => hex.ok(),
            (_, Some(number), ..) => number.as_str().parse().ok(),
            (_, _, Some(name), _) => Some(match name.as_str().to_ascii_lowercase().as_str() {
                "amp" => b'&',
                "quot" => b'"',
                "apos" => b'\'',
                "lt" => b'<',
                "gt" => b'>',
                "colon" => b':',
                "sol" => b'/',
                "commat" => b'@',
                "equals" => b'=',
                "quest" => b'?',
                _ => b'#',
            }),
            (.., escaped) => escaped.map(|escaped| escaped.as_str().as_bytes()[0]),
        };
        let Some(letter) = letter.filter(u8::is_ascii) else {
            continue;
        };
        out.text += &text[end..whole.start()];
        out.from.extend(&from[end..=whole.start()]);
        out.text.push(char::from(letter));
        end = whole.end();
    }
    out.text += &text[end..];
    out.from.extend(&from[end..]);
    (end > 0).then_some(out)
}

// ---------------------------------------------------------------- what is a secret

/// `me:pw@` after `://`. A password can hold every character, but `:5173/` is a port.
fn credentials(text: &str) -> Vec<Range<usize>> {
    let port = pattern!(r"^[^:]*:\d{1,5}[/?#]");
    let plain = pattern!(r#"^[^\s/?#'"`<>]*@"#);
    let odd = pattern!(r#"^[^\s/?#'"`<>\[:@]*:[^\s"'`<>]*@"#);
    let addresses = text.match_indices("://").filter_map(|(at, start)| {
        let rest = &text[at + start.len()..];
        let odd = || odd.find(rest).filter(|_| !port.is_match(rest));
        Some(at + start.len()..at + start.len() + plain.find(rest).or_else(odd)?.end())
    });
    addresses.collect()
}

/// Values with a name that says what they are.
fn named_values(text: &str) -> Vec<Range<usize>> {
    let name = pattern!(r#"([\w.\-\[\]%$]+)(["'`\]]*)(\s*)(=>|=|:)(\s*)"#);
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(parts) = name.captures_at(text, at) {
        let name = parts.get(1).expect("it matched");
        let written_apart = parts[2].len() + parts[3].len() + parts[5].len() > 0;
        at = parts.get(0).expect("it matched").end();
        let in_address = !written_apart && &parts[4] == "=" && text[..name.start()].ends_with(['?', '&', ';', '#']);
        // Its value can be cut short at the level where the name is plain.
        let plain = levels(name.as_str())
            .last()
            .map_or(name.as_str().to_owned(), |level| level.text);
        if is_code(&plain) || !is_secret(&plain, in_address) {
            continue;
        }
        let is_header = &parts[4] == ":" && pattern!(r"(?i)(authorization|cookie)$").is_match(name.as_str());
        if let Some(value) = value(&text[at..], is_header, !parts[3].is_empty() && &parts[4] == "=") {
            found.push(at + value.start..at + value.end);
            at += value.end;
        }
    }
    found
}

/// `in_address`: names that are only suspect in the query of an address, such as `code`.
fn is_secret(name: &str, in_address: bool) -> bool {
    const PARTS: [&str; 12] = [
        "token",
        "signature",
        "passw",
        "passphrase",
        "pwd",
        "secret",
        "credential",
        "jwt",
        "bearer",
        "session",
        "sessid",
        "cookie",
    ];
    const KEYS: [&str; 8] = ["api", "access", "private", "secret", "license", "client", "app", "auth"];
    const WORDS: [&str; 18] = [
        "key", "sig", "pass", "pw", "pin", "code", "otp", "totp", "mfa", "tan", "sid", "hash", "hmac", "nonce", "salt",
        "ticket", "invite", "appid",
    ];
    let plain: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    let plain = plain.to_ascii_lowercase();
    let is_author = plain.contains("author") && !plain.contains("authoriz");
    if PARTS.iter().any(|part| plain.contains(part)) || plain.contains("auth") && !is_author {
        return true;
    }
    if plain
        .strip_suffix("key")
        .is_some_and(|before| KEYS.iter().any(|key| before.ends_with(key)))
    {
        return true;
    }
    let mut words = pattern!(r"[A-Z]?[a-z]+|[A-Z]+|\d+").find_iter(name);
    in_address
        && (WORDS.contains(&plain.as_str())
            || words.any(|word| WORDS.contains(&word.as_str().to_ascii_lowercase().as_str())))
}

/// Where the value is that `text` starts with. `None` when it can't be a secret.
fn value(text: &str, is_header: bool, in_sql: bool) -> Option<Range<usize>> {
    // Without its end when the text was cut off.
    let quoted = pattern!(r#"^(?:"(?:[^"\\\n]|\\.)*|'(?:[^'\\\n]|\\.|'')*|\[[^\]\n]*)"#).find(text);
    let bare = || pattern!(r#"^(?:[^\s&"'<>`:]|[^\s&"'<>`]\B|'\w)(?:[^\s&"'<>`]|'\w)*"#).find(text);
    let header = || pattern!(r#"^[^\n"'<>`]+"#).find(text).filter(|_| is_header);
    let place = match quoted {
        Some(quoted) => 1..quoted.end(),
        None => header().or_else(bare)?.range(),
    };
    let words = text[place.clone()].trim_end_matches([')', ',', ';', '}', ']', '.']);
    // `(using password: YES)`, `token = ?` and `a.token = b.token`.
    let is_none = pattern!(r"(?i)^(|yes|no|true|false|null|none|empty|required|\?|:\w+|\$\d+|\*+)$").is_match(words);
    let is_column = in_sql && quoted.is_none() && pattern!(r"^\w+\.\w+$").is_match(words);
    (!is_none && !is_column).then_some(place)
}

/// Secrets that need no name.
fn known_forms(text: &str) -> Vec<Range<usize>> {
    let forms = pattern!(r"(?i)\bbearer\s+([\w\-.~+/=]{6,})|\bbasic\s+([a-z0-9+/]{8,}={0,2})|\b(eyJ[\w-]+\.[\w.-]+)");
    let found = forms.captures_iter(text).filter_map(|found| {
        // `basic information` is no header.
        let basic = found
            .get(2)
            .filter(|basic| basic.as_str().chars().any(|c| !c.is_ascii_lowercase()));
        Some(found.get(1).or(basic).or(found.get(3))?.range())
    });
    found.collect()
}

/// Long random parts, and what comes after a part such as `reset-password`. Not the names of files with code.
fn parts_of_paths(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let (mut before, mut end) = ("", 0);
    for part in pattern!(r#"([/=])([^/\s?#&"'<>`,;()=]+)"#).captures_iter(text) {
        let (whole, part, in_path) = (
            part.get(0).expect("it matched"),
            part.get(2).expect("it matched"),
            &part[1] == "/",
        );
        let after = if in_path && whole.start() == end { before } else { "" };
        (before, end) = (part.as_str(), whole.end());
        // What is encoded looks random too. Its turn comes when it no longer is.
        if is_code(part.as_str()) || levels(part.as_str()).next().is_some() {
            continue;
        }
        let file = pattern!(r"^([^.]+)\.[A-Za-z]\w{0,4}$").captures(part.as_str());
        let name = file
            .as_ref()
            .map_or(part.as_str(), |file| file.get(1).expect("it matched").as_str());
        let gives_access = pattern!(r"(?i)passw|token|secret|reset|verif|confirm|invit|magic|activat|unsubscribe");
        let is_word = pattern!(r"^(?:[^A-Z\d]+|(?:[A-Z][a-z]+)+)$").is_match(name);
        let follows = file.is_none() && name.len() >= 6 && !is_word && gives_access.is_match(after);
        // The name of a file in a cache is a hash of what is in it. It opens nothing, and tells one file from another.
        let is_cached = file.is_some() && in_path && is_in_cache(&text[..part.start()]);
        if follows || is_random(name) && !is_cached {
            found.push(part.start()..part.start() + name.len());
        }
    }
    found
}

/// Whether a path on disk that ends here is in the cache of a framework. Only from the start of the path on: the same
/// folder in an address can hold files that are only for who knows their name.
fn is_in_cache(before: &str) -> bool {
    const CACHES: [&str; 3] = ["storage/runtime/cache/", "storage/framework/cache/", "var/cache/"];
    let path = before
        .rsplit(|c: char| c.is_whitespace() || "\"'`<>".contains(c))
        .next();
    path.is_some_and(|path| {
        let path = path.strip_prefix("/var/www/html/").unwrap_or(path);
        CACHES.iter().any(|cache| path.starts_with(cache))
    })
}

/// The name of a file with code, perhaps with a line. A fix needs those.
fn is_code(name: &str) -> bool {
    pattern!(r"\.(?:php|twig|html|js|css|vue)(?::\d+)?$").is_match(name)
}

/// Letters, capitals and digits that change all the time, as in no word or number.
fn is_random(part: &str) -> bool {
    let changes = part.as_bytes().windows(2).filter(|two| {
        let is_digit = [two[0].is_ascii_digit(), two[1].is_ascii_digit()];
        let are_letters = two.iter().all(u8::is_ascii_alphanumeric);
        are_letters && (is_digit[0] != is_digit[1] || two[0].is_ascii_lowercase() && two[1].is_ascii_uppercase())
    });
    let length = part.bytes().filter(u8::is_ascii_alphanumeric).count();
    length >= 16 && changes.count() * 4 >= length
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All ways in which a text can stand in another one.
    fn encoded(text: &str) -> Vec<String> {
        let each = |form: &dyn Fn(u8) -> String| -> String {
            text.bytes()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        char::from(c).to_string()
                    } else {
                        form(c)
                    }
                })
                .collect()
        };
        let percent = each(&|c| format!("%{c:02X}"));
        vec![
            percent.to_ascii_lowercase().replace("sekret", "SEKRET"),
            percent.replace('%', "%25"),
            percent.replace('%', "%2525"),
            each(&|c| format!("&#{c};")),
            each(&|c| format!("&#x{c:x};")),
            each(&|c| format!("\\u{c:04x}")),
            each(&|c| format!("\\\\u{c:04X}")),
            each(&|c| format!("\\x{c:02x}")),
            text.replace('&', "&amp;").replace('"', "&quot;"),
            text.replace('&', "&amp;amp;"),
            text.replace('/', "\\/").replace('"', "\\\""),
            text.replace('/', "\\\\\\/").replace('"', "\\\\\\\""),
            percent,
        ]
    }

    #[test]
    fn keeps_the_names_of_files_in_a_cache() {
        let hash = "CraftCMS47c07bb3e6d1b3131d02a4136e1aa50a.bin";
        for text in [
            format!("Looked up 6×: storage/runtime/cache/47/{hash}"),
            format!("/var/www/html/storage/framework/cache/data/4f/{hash}"),
        ] {
            assert_eq!(masked(&text), text);
        }
        for text in [
            format!("https://files.test/cache/47/{hash}"),
            format!("Page: GET www.shop.test/cache/exports/{hash}"),
            format!("Page: GET /storage/framework/cache/{hash}"),
            format!("https://files.test/download?file=storage/runtime/cache/47/{hash}"),
            format!("https://files.test/a(1)/storage/runtime/cache/47/{hash}"),
            format!("//cdn.test/var/cache/{hash}"),
            format!("storage/runtime/sessions/{hash}"),
            format!("storage/cached/{hash}"),
            "storage/runtime/cache/47/a8Kd02LmQ7xZ91bTr5Yc".to_owned(),
        ] {
            assert!(has_mask(&masked(&text)), "{text}");
        }
    }

    #[test]
    fn leaves_credentials_out_of_addresses() {
        for (text, expected) in [
            ("https://me:pw@api.test/a?b=c", "https://api.test/a?b=c"),
            ("https://me:p@ss@api.test", "https://api.test"),
            ("https://token@api.test", "https://api.test"),
            ("redis://:pw@cache:6379", "redis://cache:6379"),
            (
                "mysql://root:pw@db:3306/x and ftp://a:b@c",
                "mysql://db:3306/x and ftp://c",
            ),
            (
                r#"{"url":"https:\/\/me:pw@api.test\/a"}"#,
                r#"{"url":"https:\/\/api.test\/a"}"#,
            ),
            // A password that isn't encoded as it should be.
            ("https://me:a/pw@api.test/a", "https://api.test/a"),
            ("https://me:a#p?w@api.test/a", "https://api.test/a"),
            ("a?proxy=http%3A%2F%2Fme%3Apw%40p.test", "a?proxy=http%3A%2F%2Fp.test"),
            // No credentials in these.
            (
                "http://localhost:5173/@vite/client",
                "http://localhost:5173/@vite/client",
            ),
            (
                "https://api.test:8443?mail=a@b.test",
                "https://api.test:8443?mail=a@b.test",
            ),
            ("https://api.test/a:b@c", "https://api.test/a:b@c"),
            ("http://[::1]:80/@a", "http://[::1]:80/@a"),
            ("https://api.test?mail=a@b.test", "https://api.test?mail=a@b.test"),
            (
                "Access denied for user 'db'@'web' at https://a.test",
                "Access denied for user 'db'@'web' at https://a.test",
            ),
        ] {
            assert_eq!(without_credentials(text.to_owned()), expected);
        }
        for text in encoded("https://me:SEKRET@api.test/a") {
            let stripped = without_credentials(text.clone());
            assert!(
                !stripped.contains("SEKRET") && stripped.contains("api"),
                "{text} → {stripped}"
            );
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
    fn masks_values_by_their_name_in_addresses() {
        for name in [
            "token",
            "access_token",
            "X-Amz-Signature",
            "password",
            "user[password]",
            "user%5Bpassword%5D",
            "tok%65n",
            "token[]",
            "apiKey",
            "api_key",
            "KEY",
            "sig",
            "client_secret",
            "code",
            "authCode",
            "session",
            "PHPSESSID",
            "sid",
            "otp",
            "hash",
            "bearer",
            "pw",
            "appid",
        ] {
            let text = format!("GET /a?page=2&{name}=abc%26d&sort=x, or /b#{name}=e'f and /c?x=1;{name}=g");
            let expected = format!("GET /a?page=2&{name}=***&sort=x, or /b#{name}=*** and /c?x=1;{name}=***");
            assert_eq!(masked(&text), expected);
        }
        // Whatever is around it stays.
        assert_eq!(
            masked("/a?token=S1&next=https%3A%2F%2Fx.test%2F%3Fa%3D1%26token%3DS2%26b%3D2&c=3"),
            "/a?token=***&next=https%3A%2F%2Fx.test%2F%3Fa%3D1%26token%3D***%26b%3D2&c=3"
        );
    }

    #[test]
    fn masks_at_every_level_of_encoding() {
        for secret in [
            "https://x.test/?a=1&token=SEKRET",
            "https://x.test/cb#access_token=SEKRET",
            r#"{"user":"me","password":"SEKRET"}"#,
            "Authorization: Bearer SEKRET",
        ] {
            for text in encoded(secret) {
                assert!(!masked(&text).contains("SEKRET"), "{text} → {}", masked(&text));
                let inside = format!("https://api.test/a?page=2&next={text}");
                assert!(!masked(&inside).contains("SEKRET"), "{inside} → {}", masked(&inside));
            }
        }
    }

    #[test]
    fn masks_secrets_outside_addresses() {
        for (text, expected) in [
            (r#"{"token":"S","user":"me"}"#, r#"{"token":"***","user":"me"}"#),
            (r#"{"password": "a \"b\" c", "n": 1}"#, r#"{"password": "***", "n": 1}"#),
            // Cut off.
            (r#"{"password": "abc…"#, r#"{"password": "***"#),
            (r#"{"tokens": ["a","b"], "n": 1}"#, r#"{"tokens": [***], "n": 1}"#),
            ("['api_key' => 'S', 'n' => 1]", "['api_key' => '***', 'n' => 1]"),
            ("mysql:host=db;user=me;password=S", "mysql:host=db;user=me;password=***"),
            ("host=db password=S user=me", "host=db password=*** user=me"),
            ("Authorization: Basic bWU6cHc=", "Authorization: ***"),
            ("Cookie: a=b; c=d", "Cookie: ***"),
            ("-H 'X-Api-Key: S' -v", "-H 'X-Api-Key: ***' -v"),
            ("sent Bearer abc.def-123 to", "sent Bearer *** to"),
            ("got eyJhbGci.eyJzdWIi.c2ln here", "got *** here"),
            (
                "where `password` = 'S' and a = 'b'",
                "where `password` = '***' and a = 'b'",
            ),
        ] {
            assert_eq!(masked(text), expected);
        }
    }

    #[test]
    fn masks_random_parts_of_paths() {
        for (text, expected) in [
            ("/reset-password/SEKRET?email=a", "/reset-password/***?email=a"),
            ("/verify/481516", "/verify/***"),
            ("/a/3f2504e0-4f89-41d3-9a0c-0305e82c3301/b", "/a/***/b"),
            ("/d/9f86d081884c7d659a2feaa0c55ad015.pdf", "/d/***.pdf"),
            ("/s/Xk29fLq0Zp7RtB3vNw8c", "/s/***"),
            ("/a?k=9f86d081884c7d659a2feaa0c55ad015", "/a?k=***"),
        ] {
            assert_eq!(masked(text), expected);
        }
    }

    #[test]
    fn leaves_what_a_fix_needs() {
        for text in [
            "/a?keyword=x&monkey=y&page=3&design=z&author=5&zip=1",
            "/news/2024-12-25-the-10-best-tips-for-2025-and-5-more",
            "/uploads/_card@2x/exhibition-17-1920x1080.webp",
            "/var/www/html/storage/framework/views/9f86d081884c7d659a2feaa0c55ad015.php(23)",
            "/var/www/html/vendor/laravel/framework/src/Illuminate/Auth/Passwords/PasswordBroker.php:41",
            "auth/passwords/reset.blade.php, /password/reset, /Passwords/TokenRepository/x",
            "select * from `tokens` where `token` = ? and `password` = :qp0 and a.token = b.token and hash = $1",
            "Access denied for user 'db'@'web' (using password: YES)",
            "SQLSTATE[42S22]: Unknown column 'password' in 'where clause'",
            "Illuminate\\Auth\\AuthManager->guard(), Auth::user(), Token::class",
            "CSRF token mismatch. The status code: 419, for basic information",
            "Trace: 9f86d081884c7d659a2feaa0c55ad015",
            "a%20b &amp; 100% \\n \\u00e9 &#8230;",
        ] {
            assert_eq!(masked(text), text);
        }
    }
}
