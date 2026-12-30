//! Reading SQL as text: normalising it like analyze.php does, and what a statement says about itself.

use std::sync::LazyLock;

use regex::Regex;

macro_rules! pattern {
    ($text:expr) => {{
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a valid pattern"));
        &*PATTERN
    }};
}

/// Of a table with its schema. Databases allow no longer ones.
const LONGEST_NAME: usize = 130;

const TEXT_LITERAL: &str = r"'(?:[^'\\]|\\.|'')*'";

/// The statement with its values replaced by `?`. Must give the same text as `normalizeSql()` in
/// analyze.php, because both have to find the same loops. `\w`, `\d` and `\s` are ASCII there.
pub(crate) fn normalize(sql: &str) -> String {
    let s = pattern!(r"(?s)/\*.*?\*/").replace_all(sql, " ");
    let s = s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    let s = pattern!(r"[ \t\n\r\x0B\x0C]+").replace_all(s, " ");
    let s = pattern!(r":[0-9A-Za-z_]+").replace_all(&s, "?");
    let s = pattern!(TEXT_LITERAL).replace_all(&s, "?");
    let s = replace_numbers(&s);
    let s = pattern!(r"(?-u:\b)(?i-u:IN) *\( *\?(?: *, *\?)* *\)").replace_all(&s, "IN (?+)");
    pattern!(r"(\( *\?(?: *, *\?)* *\))(?: *, *\( *\?(?: *, *\?)* *\))+")
        .replace_all(&s, "$1, ...")
        .into_owned()
}

/// PHP's `(?<![\w`.])-?\d+(?:\.\d+)?\b` replaced by `?`. The regex crate has no look-behind.
fn replace_numbers(sql: &str) -> String {
    let number = pattern!(r"-?[0-9]+(?:\.[0-9]+)?(?-u:\b)");
    let mut out = String::with_capacity(sql.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(m) = number.find_at(sql, from) {
        let before = sql[..m.start()].bytes().next_back();
        if before.is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'`' | b'.')) {
            from = m.start() + 1; // a digit or a minus, so one byte
            continue;
        }
        out.push_str(&sql[copied..m.start()]);
        out.push('?');
        (copied, from) = (m.end(), m.end());
    }
    out.push_str(&sql[copied..]);
    out
}

/// Whether the text holds placeholders, so that its runs can differ in their values.
pub(crate) fn has_placeholders(sql: &str) -> bool {
    let without_text = pattern!(TEXT_LITERAL).replace_all(sql, "''");
    pattern!(r"\?|(?:^|[^:]):[0-9A-Za-z_]|\$[0-9]").is_match(&without_text)
}

/// Asks which tables there are. Frameworks ask for the columns of a table they use; this is mostly a module or package that
/// looks whether its own table is there, and that also happens on a live site.
pub(crate) fn is_table_check(normalized: &str) -> bool {
    let is_list = pattern!(
        r"(?i-u)^\s*SHOW\s+(?:FULL\s+)?TABLES\b|\binformation_schema[`\x22]?\.[`\x22]?tables\b|\bsqlite_master\b(?su:.)*\btype\b|\bpg_class\b(?su:.)*\brelname\b"
    );
    // With these it asks for more than the names.
    let is_more = pattern!(
        r"(?i-u)\b(?:columns|key_column_usage|table_constraints|statistics|pg_attribute|pg_constraint|pg_index)\b"
    );
    is_list.is_match(normalized) && !is_more.is_match(normalized)
}

/// Takes or releases a lock that has a name.
pub(crate) fn is_lock(normalized: &str) -> bool {
    pattern!(r"(?i-u)^\s*(?:SELECT|DO)\s+(?:GET_LOCK|RELEASE_LOCK|IS_FREE_LOCK|pg_\w*advisory\w*)\s*\(")
        .is_match(normalized)
}

/// Other questions about the structure of tables: frameworks cache these outside dev mode.
pub(crate) fn is_schema(normalized: &str) -> bool {
    !is_table_check(normalized) && pattern!(
        r"(?i-u)\binformation_schema\b|\bpg_catalog\b|\bpg_(?:attribute|class|constraint|index|namespace|type)\b|\bsqlite_master\b|^\s*SHOW\s+(?:FULL\s+)?(?:COLUMNS|FIELDS|TABLES|INDEX|INDEXES|KEYS|CREATE\s+TABLE)\b|^\s*DESC(?:RIBE)?\s|^\s*PRAGMA\s"
    )
    .is_match(normalized)
}

/// Statements about the connection or the transaction. Running them twice says nothing.
pub(crate) fn is_session(sql: &str) -> bool {
    pattern!(r"(?i)^\s*(?:SET|USE|BEGIN|START|COMMIT|ROLLBACK|SAVEPOINT|RELEASE|LOCK|UNLOCK)\b").is_match(sql)
}

/// Whether a normalised statement can be meant to run again: it calls a function that gives something else every
/// time or that does something, or it locks rows. Only softens the advice, so it may be too careful.
pub(crate) fn may_be_on_purpose(normalized: &str) -> bool {
    pattern!(
        r"(?i)\b(?:NEXTVAL|CURRVAL|SETVAL|LASTVAL|LAST_INSERT_ID|FOUND_ROWS|ROW_COUNT|UUID|UUID_SHORT|UUID_GENERATE_V\w+|GEN_RANDOM_UUID|RAND|RANDOM|SLEEP|PG_SLEEP|GET_LOCK|RELEASE_LOCK|PG_\w*ADVISORY\w*)\s*\(|\bFOR\s+(?:UPDATE|SHARE)\b|\bLOCK\s+IN\s+SHARE\s+MODE\b"
    )
    .is_match(normalized)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verb {
    Select,
    Insert,
    /// Update or delete.
    Change,
    /// Such as `COMMIT`, `ALTER` or `CALL`.
    Other,
}

pub(crate) fn verb(sql: &str) -> Verb {
    let sql = pattern!(r"(?s)^(?:\s|/\*.*?\*/|\()+").replace(sql, "");
    let first = pattern!(r"^\w+")
        .find(&sql)
        .map_or("", |word| word.as_str())
        .to_ascii_uppercase();
    match first.as_str() {
        "INSERT" | "REPLACE" => Verb::Insert,
        "UPDATE" | "DELETE" => Verb::Change,
        // The statement itself comes right after the parentheses of its common tables.
        "WITH" => match pattern!(r"(?i)\)\s*(INSERT|REPLACE|UPDATE|DELETE|SELECT)\b").captures(&sql) {
            Some(found) => verb(&found[1]),
            None => Verb::Select,
        },
        "SELECT" => Verb::Select,
        _ => Verb::Other,
    }
}

pub(crate) fn is_write(sql: &str) -> bool {
    matches!(verb(sql), Verb::Insert | Verb::Change)
}

/// Whether the filter has the form that Eloquent gives a relation: `t.x_id = ? and t.x_id is not null`.
pub(crate) fn is_eloquent_relation(sql: &str) -> bool {
    let sql = sql.to_ascii_lowercase();
    let mut columns = pattern!(r#"([\w.`"]+) is not null"#).captures_iter(&sql);
    columns.any(|found| sql.contains(&format!("{} = ?", &found[1])))
}

/// The function of a statement that asks for one total and not for rows, such as `count`.
pub(crate) fn aggregate(sql: &str) -> Option<String> {
    let found = pattern!(r"(?i)^\s*SELECT\s+(?:DISTINCT\s+)?(COUNT|SUM|AVG|MIN|MAX|EXISTS)\s*\(").captures(sql)?;
    let grouped = pattern!(r"(?i)\bGROUP\s+BY\b").is_match(sql);
    (!grouped).then(|| found[1].to_ascii_lowercase())
}

/// The `LIMIT` that ends a statement, as text, and whether an `ORDER BY` belongs to it.
pub(crate) fn final_limit(sql: &str) -> Option<(&str, bool)> {
    let found = pattern!(r"(?is)(\bORDER\s+BY\b[^;]*?)?\bLIMIT\s+([^\s()]+)\s*;?\s*$").captures(sql)?;
    let limit = found.get(2)?.as_str();
    // An ORDER BY inside a subquery closes a parenthesis that it didn't open.
    let ordered = found
        .get(1)
        .is_some_and(|order| order.as_str().matches(')').count() <= order.as_str().matches('(').count());
    Some((limit.trim_end_matches(';'), ordered))
}

/// Filters or sorts on a value inside JSON.
pub(crate) fn filters_on_json(sql: &str) -> bool {
    pattern!(r"(?is)\b(?:WHERE|ORDER\s+BY)\b.*(?:\bJSON_(?:EXTRACT|VALUE|CONTAINS)\s*\(|->)").is_match(sql)
}

/// A subquery among the columns that works out a total for every row: its function and table.
pub(crate) fn total_per_row(normalized: &str) -> Option<(String, String)> {
    let found = pattern!(r#"(?is),\s*\(select\s+(count|sum|max|min|avg)\(.*?\bfrom\s+[`"\[]?([\w.$]+)"#)
        .captures(normalized)?;
    let is_name = found[2].len() <= LONGEST_NAME;
    is_name.then(|| (found[1].to_ascii_lowercase(), found[2].to_owned()))
}

pub(crate) fn sorts(sql: &str) -> bool {
    pattern!(r"(?i)\bORDER\s+BY\b").is_match(sql)
}

/// The tables a statement names, each once, with the depth in parentheses.
fn tables_with_depth(sql: &str) -> Vec<(&str, i32)> {
    let table = pattern!(
        r#"(?i)(?:\b(KEY|FOR)\s+)?\b(?:FROM|JOIN|INTO|UPDATE)\s+(?:(?:IGNORE|LOW_PRIORITY|ONLY)\s+)?[`"\[]?([\w.$]+)"#
    );
    let mut out: Vec<(&str, i32)> = Vec::new();
    let (mut depth, mut counted) = (0, 0);
    for found in table.captures_iter(sql) {
        let Some(name) = found.get(2) else { continue };
        // `ON DUPLICATE KEY UPDATE` and `FOR UPDATE` name no table.
        if found.get(1).is_some()
            || ["select", "dual"]
                .iter()
                .any(|word| name.as_str().eq_ignore_ascii_case(word))
        {
            continue;
        }
        for byte in sql[counted..name.start()].bytes() {
            depth += i32::from(byte == b'(') - i32::from(byte == b')');
        }
        counted = name.start();
        match out.iter_mut().find(|(known, _)| *known == name.as_str()) {
            Some(known) => known.1 = known.1.min(depth),
            None => out.push((name.as_str(), depth)),
        }
    }
    out
}

/// The table a statement is about: the first one outside subqueries.
pub(crate) fn main_table(sql: &str) -> Option<&str> {
    let mut tables = tables_with_depth(sql);
    tables.retain(|(name, _)| name.len() <= LONGEST_NAME);
    let depth = tables.iter().map(|t| t.1).min()?;
    tables.iter().find(|t| t.1 == depth).map(|t| t.0)
}

/// What a query does and with which tables: `SELECT elements, relations`.
pub(crate) fn brief(sql: &str) -> String {
    const SHOWN: usize = 3;
    let mut out: String = sql
        .trim_start_matches([' ', '('])
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    out.make_ascii_uppercase();
    if let Some(function) = aggregate(sql) {
        out.push(' ');
        out.push_str(&function.to_ascii_uppercase());
    }
    let main = main_table(sql);
    let names: Vec<&str> = main
        .into_iter()
        .chain(
            tables_with_depth(sql)
                .into_iter()
                .map(|t| t.0)
                .filter(|t| Some(*t) != main),
        )
        .collect();
    if !names.is_empty() {
        out.push(' ');
        out.push_str(&names[..names.len().min(SHOWN)].join(", "));
    }
    if names.len() > SHOWN {
        out.push_str(&format!(" +{}", names.len() - SHOWN));
    }
    if out.is_empty() { "query".to_owned() } else { out }
}

/// For display: `SELECT … (9 columns) FROM`, so that the tables and the filter are in sight.
pub fn shorten(sql: &str) -> String {
    let bytes = sql.as_bytes();
    if !bytes
        .get(..7)
        .is_some_and(|start| start.eq_ignore_ascii_case(b"select "))
    {
        return sql.to_owned();
    }
    let is_from = |i: usize| {
        bytes[i - 1].is_ascii_whitespace()
            && bytes
                .get(i..i + 5)
                .is_some_and(|w| w[..4].eq_ignore_ascii_case(b"from") && w[4].is_ascii_whitespace())
    };
    let (mut depth, mut columns, mut quoted) = (0, 1, false);
    for (i, byte) in bytes.iter().enumerate().skip(7) {
        match byte {
            b'\'' => quoted = !quoted,
            _ if quoted => {}
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => columns += 1,
            b'f' | b'F' if depth == 0 && is_from(i) => {
                if columns > 3 {
                    return format!("{}… ({columns} columns) {}", &sql[..7], &sql[i..]);
                }
                break;
            }
            _ => {}
        }
    }
    sql.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_like_analyze_php() {
        for (sql, expected) in [
            (
                "select  *\n from t where a = 1 and b = 'x''y'",
                "select * from t where a = ? and b = ?",
            ),
            ("/* hi */ select 1", "select ?"),
            (
                "select * from t where id in (1, 2,3)",
                "select * from t where id IN (?+)",
            ),
            (
                "select * from t where id = :qp0 LIMIT 10",
                "select * from t where id = ? LIMIT ?",
            ),
            (
                "insert into t (a,b) values (1,2), (3, 4),(5,6)",
                "insert into t (a,b) values (?,?), ...",
            ),
            (
                "select t1.c2 from `t1` where x=-1.5",
                "select t1.c2 from `t1` where x=?",
            ),
            ("select a-1, 12abc, 1.5x", "select a-?, 12abc, ?.5x"),
            (r"select '\'' , 'é' from t2", "select ? , ? from t2"),
        ] {
            assert_eq!(normalize(sql), expected);
        }
    }

    #[test]
    fn tells_placeholders_from_text() {
        assert!(has_placeholders("select * from t where a = ?"));
        assert!(has_placeholders("select * from t where a = :a"));
        assert!(has_placeholders("select * from t where a = $1"));
        assert!(!has_placeholders(
            "select * from t where a = 'why? 10:30' and b::text = 'x'"
        ));
    }

    #[test]
    fn finds_the_table_a_statement_is_about() {
        assert_eq!(
            main_table("select * from (select id from `inner`) `s` inner join `outer` on 1"),
            Some("outer")
        );
        assert_eq!(main_table("select (select count(*) from b) from a"), Some("a"));
        assert_eq!(
            main_table("insert into t (a) values (?) on duplicate key update a = ?"),
            Some("t")
        );
        assert_eq!(main_table("select * from t for update"), Some("t"));
        assert_eq!(main_table("select ?"), None);
    }

    #[test]
    fn describes_a_statement() {
        assert_eq!(
            brief("select * from `a` inner join `b` on 1 join c join d"),
            "SELECT a, b, c +1"
        );
        assert_eq!(brief("select count(*) from `a`"), "SELECT COUNT a");
        assert_eq!(brief(""), "query");
        assert_eq!(shorten("select a, b, c, d(1, 2) from t"), "select … (4 columns) from t");
        assert_eq!(shorten("select a from t"), "select a from t");
        assert_eq!(shorten("sélect"), "sélect");
    }

    #[test]
    fn recognises_what_a_statement_asks() {
        assert_eq!(
            aggregate("select sum(`q`) as aggregate from s where id = ?").as_deref(),
            Some("sum")
        );
        assert_eq!(aggregate("select sum(q) from s group by id"), None);
        assert_eq!(
            final_limit("select * from p where id = ? order by abs(d) desc limit 1"),
            Some(("1", true))
        );
        assert_eq!(
            final_limit("select * from (select a from b order by c) x limit 5"),
            Some(("5", false))
        );
        assert_eq!(final_limit("select * from (select a from b limit 1) x"), None);
        assert!(is_schema("SHOW FULL COLUMNS FROM `t`"));
        assert!(is_schema(
            "select table_name, column_name from information_schema.columns where table_schema = ?"
        ));
        for sql in [
            "SHOW FULL TABLES WHERE Table_type = ?",
            "show tables like ?",
            "select exists (select 1 from information_schema.tables where table_schema = ? and table_name = ?) as `exists`",
            "select exists (select 1 from \"main\".sqlite_master where name = ? and type = ?) as \"exists\"",
            "select exists (select 1 from pg_class c, pg_namespace n where n.nspname = ? and c.relname = ?)",
        ] {
            assert!(is_table_check(sql) && !is_schema(sql), "{sql}");
        }
        assert!(!is_table_check(
            "select c.relname, a.attname from pg_class c join pg_attribute a on a.attrelid = c.oid"
        ));
        assert!(is_lock("SELECT GET_LOCK(?, ?)") && is_lock("select pg_try_advisory_lock(?)"));
        assert!(!is_lock("select * from locks"));
        assert!(is_session("SAVEPOINT trans2"));
        for sql in [
            "select nextval(?)",
            "select UUID()",
            "select * from t where id = ? for update",
        ] {
            assert!(may_be_on_purpose(sql), "{sql}");
        }
        for sql in [
            "select * from t where a > NOW()",
            "select * from t where id = UUID_TO_BIN(?)",
            "select `rand` from t",
        ] {
            assert!(!may_be_on_purpose(sql), "{sql}");
        }
        let locked = "with x as (select max(id) from t) select * from x for update";
        assert_eq!(verb(locked), Verb::Select);
        assert_eq!(
            verb("with x as (delete from t returning id) select * from x"),
            Verb::Select
        );
        assert_eq!(verb("/* x */ (select 1) union (select 2)"), Verb::Select);
        assert_eq!(verb("with x as (select 1) insert into t select * from x"), Verb::Insert);
        assert_eq!(verb("delete from t"), Verb::Change);
        assert_eq!([verb("COMMIT"), verb("truncate t"), verb("")], [Verb::Other; 3]);
        assert!(is_eloquent_relation(
            "select * from `m` where `m`.`a_id` = ? and `m`.`a_id` is not null"
        ));
        assert!(!is_eloquent_relation(
            "select * from `m` where `a_id` = ? and `b` is not null"
        ));
        assert!(filters_on_json("select a from t where JSON_EXTRACT(c, '$.x') = 1"));
        assert!(!filters_on_json("select JSON_EXTRACT(c, '$.x') from t where a = 1"));
        assert_eq!(
            total_per_row("select p.*, (select count(*) from `reviews` where 1) from p"),
            Some(("count".into(), "reviews".into()))
        );
    }
}
