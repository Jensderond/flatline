//! SQL as people like to read it: each clause on its own line, with its keywords in bold.

use rune::Span;

use crate::theme::*;

const CLAUSES: [&str; 13] = [
    "from",
    "inner join",
    "left join",
    "right join",
    "join",
    "where",
    "group by",
    "having",
    "order by",
    "limit",
    "values",
    "on duplicate",
    "set",
];
const KEYWORDS: [&str; 37] = [
    "select",
    "from",
    "inner",
    "left",
    "right",
    "join",
    "on",
    "where",
    "and",
    "or",
    "order",
    "group",
    "having",
    "by",
    "limit",
    "offset",
    "values",
    "insert",
    "into",
    "update",
    "delete",
    "set",
    "as",
    "is",
    "not",
    "null",
    "in",
    "asc",
    "desc",
    "show",
    "full",
    "count",
    "sum",
    "cast",
    "duplicate",
    "key",
    "between",
];

#[derive(Clone, Copy, PartialEq)]
enum Piece {
    Word,
    /// Between quotes or backticks.
    Quoted,
    Other,
}

/// Cuts the text into words, quoted pieces and what stands between them.
fn pieces(sql: &str) -> Vec<(Piece, &str)> {
    let mut out = Vec::new();
    let mut rest = sql;
    while let Some(first) = rest.chars().next() {
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let (piece, end) = match first {
            '\'' | '"' | '`' => {
                let close = rest[1..].find(first).map_or(rest.len(), |at| at + 2);
                (Piece::Quoted, close)
            }
            c if is_word(c) => (Piece::Word, rest.find(|c| !is_word(c)).unwrap_or(rest.len())),
            c => (Piece::Other, c.len_utf8()),
        };
        out.push((piece, &rest[..end]));
        rest = &rest[end..];
    }
    out
}

fn starts_with_words(text: &str, words: &str) -> bool {
    let start = text.get(..words.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(words))
        && !text[words.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
}

/// The text on several lines, and how to show its parts.
pub fn layout(sql: &str) -> (String, Vec<Span>) {
    let mut text = String::with_capacity(sql.len() + 16);
    let mut spans = Vec::new();
    let mut depth = 0_i32;
    let mut at = 0;
    // `inner join` starts one line, not two.
    let mut clause_until = 0;
    for (piece, part) in pieces(sql.trim()) {
        let start = text.len();
        match piece {
            Piece::Word => {
                let clause = CLAUSES
                    .iter()
                    .find(|clause| starts_with_words(&sql.trim()[at..], clause));
                if let Some(clause) = clause.filter(|_| depth == 0 && at >= clause_until && text.ends_with(' ')) {
                    text.pop();
                    text.push('\n');
                    clause_until = at + clause.len();
                }
                let start = text.len();
                text.push_str(part);
                if KEYWORDS.iter().any(|keyword| part.eq_ignore_ascii_case(keyword)) {
                    spans.push(Span::new(start, text.len()).weight(600.0).color(color(SECOND)));
                }
            }
            Piece::Quoted => {
                text.push_str(part);
                if part.starts_with('`') && part.len() > 1 {
                    spans.push(Span::new(start, start + 1).color(color(SOFT)));
                    spans.push(Span::new(text.len() - 1, text.len()).color(color(SOFT)));
                }
            }
            Piece::Other => {
                depth += i32::from(part == "(") - i32::from(part == ")");
                text.push_str(part);
            }
        }
        at += part.len();
    }
    (text, spans)
}

#[cfg(test)]
mod tests {
    use super::layout;

    #[test]
    fn puts_clauses_on_their_own_line_but_not_those_of_a_subquery() {
        let sql = "select a, (select count(*) from b where c = 1) from `t` inner join `u` on u.id = t.id where x in (?) \
                   order by y limit 3";
        assert_eq!(
            layout(sql).0,
            "select a, (select count(*) from b where c = 1)\nfrom `t`\ninner join `u` on u.id = t.id\nwhere x in (?)\n\
             order by y\nlimit 3"
        );
    }

    #[test]
    fn leaves_names_and_values_alone() {
        let (text, spans) = layout("SELECT `from` FROM t WHERE a = ' where é' AND b = 'open");
        assert_eq!(text, "SELECT `from`\nFROM t\nWHERE a = ' where é' AND b = 'open");
        let marked: Vec<&str> = spans.iter().map(|s| &text[s.start as usize..s.end as usize]).collect();
        assert_eq!(marked, ["SELECT", "`", "`", "FROM", "WHERE", "AND"]);
        assert_eq!(layout("").0, "");
    }
}
