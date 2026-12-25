//! Which findings of two requests are about the same problem, also when the code around it changed a little.

use crate::analysis::{Analysis, Layer};
use crate::finding::{Evidence, Finding, Kind, Place, StatementRuns};
use crate::limits;
use crate::sql;

/// Findings that belong together. One of the two sides can be empty.
pub(crate) struct Match<'a> {
    pub pinned: Vec<&'a Finding>,
    pub current: Vec<&'a Finding>,
    pub link: Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Link {
    /// The same statement, template, address or error.
    Same,
    /// The same in another form.
    Alike,
    /// The same as long as it takes as long.
    IfEqual,
    /// They have much in common, but it can be another problem as well.
    Unsure,
}

/// The findings of a request, and then what stayed just under the limits.
struct Side<'a> {
    analysis: &'a Analysis,
    units: Vec<Unit<'a>>,
}

/// What can be recognised in the other request: a finding, or one statement of a loop.
struct Unit<'a> {
    /// Index in the findings, with those under the limits after the others.
    finding: usize,
    near: bool,
    cost_ms: f64,
    what: What<'a>,
}

enum What<'a> {
    Statement {
        row: &'a StatementRuns,
        /// Runs more than once, and not one slow run.
        repeats: bool,
        in_called_site: bool,
        place: &'a Place,
    },
    Template {
        engine: &'a str,
        part: &'a str,
        name: &'a str,
    },
    Call {
        method: &'a str,
        address: String,
        failed: bool,
    },
    Error {
        exception: &'a str,
        message: String,
        place: &'a Place,
    },
    Gap {
        before: &'a str,
        after: &'a str,
    },
    /// There is at most one of these in a request.
    Only(Kind),
}

pub(crate) fn all(analysis: &Analysis) -> impl Iterator<Item = &Finding> {
    analysis.findings.iter().chain(&analysis.near)
}

/// Every finding of both is in one of these.
pub(crate) fn find<'a>(pinned: &'a Analysis, current: &'a Analysis) -> Vec<Match<'a>> {
    let (old, new) = (Side::new(pinned), Side::new(current));
    let mut links: Vec<(usize, usize, Link)> = Vec::new();
    for wanted in [Link::Same, Link::Alike, Link::IfEqual, Link::Unsure] {
        let is_free = |links: &[(usize, usize, Link)], i, j| links.iter().all(|link| link.0 != i && link.1 != j);
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for (i, a) in old.units.iter().enumerate() {
            for (j, b) in new.units.iter().enumerate() {
                let useful = wanted == Link::Same || !(a.near && b.near);
                if useful && is_free(&links, i, j) && likeness(&old, a, &new, b) == Some(wanted) {
                    pairs.push((i, j));
                }
            }
        }
        let apart = |(i, j): &(usize, usize)| (old.units[*i].cost_ms - new.units[*j].cost_ms).abs();
        pairs.sort_by(|a, b| apart(a).total_cmp(&apart(b)));
        for (i, j) in pairs {
            if is_free(&links, i, j) {
                links.push((i, j, wanted));
            }
        }
    }
    links.extend(other_halves(&old, &new, &links));
    join(pinned, current, &old, &new, &links)
}

/// A stretch without work that is cut in two by one more query is still the same stretch, and the other way round.
fn other_halves(old: &Side, new: &Side, links: &[(usize, usize, Link)]) -> Vec<(usize, usize, Link)> {
    let mut found = Vec::new();
    for (i, j, _) in links.iter().filter(|link| link.2 == Link::IfEqual) {
        let is_half = |a: &Unit, b: &Unit| likeness(old, a, new, b) == Some(Link::IfEqual);
        for (k, unit) in old.units.iter().enumerate() {
            if links.iter().all(|link| link.0 != k) && is_half(unit, &new.units[*j]) {
                found.push((k, *j, Link::IfEqual));
            }
        }
        for (k, unit) in new.units.iter().enumerate() {
            if links.iter().all(|link| link.1 != k) && is_half(&old.units[*i], unit) {
                found.push((*i, k, Link::IfEqual));
            }
        }
    }
    found
}

/// A loop can share statements with several loops of the other request. All of those belong together.
fn join<'a>(
    pinned: &'a Analysis,
    current: &'a Analysis,
    old: &Side,
    new: &Side,
    links: &[(usize, usize, Link)],
) -> Vec<Match<'a>> {
    let (all_old, all_new): (Vec<&Finding>, Vec<&Finding>) = (all(pinned).collect(), all(current).collect());
    let mut left: Vec<(usize, usize, Link)> = links
        .iter()
        .map(|(i, j, link)| (old.units[*i].finding, new.units[*j].finding, *link))
        .collect();
    let mut groups: Vec<(Vec<usize>, Vec<usize>, Link)> = Vec::new();
    while let Some((i, j, link)) = left.pop() {
        let mut group = (vec![i], vec![j], link);
        while let Some(at) = left
            .iter()
            .position(|l| group.0.contains(&l.0) || group.1.contains(&l.1))
        {
            let (i, j, link) = left.swap_remove(at);
            group.0.push(i);
            group.1.push(j);
            group.2 = group.2.max(link);
        }
        groups.push(group);
    }
    for i in 0..all_old.len() {
        if groups.iter().all(|group| !group.0.contains(&i)) {
            groups.push((vec![i], Vec::new(), Link::Same));
        }
    }
    for j in 0..all_new.len() {
        if groups.iter().all(|group| !group.1.contains(&j)) {
            groups.push((Vec::new(), vec![j], Link::Same));
        }
    }
    let pick = |mut indexes: Vec<usize>, all: &[&'a Finding]| -> Vec<&'a Finding> {
        indexes.sort_unstable();
        indexes.dedup();
        indexes.into_iter().map(|i| all[i]).collect()
    };
    let groups = groups.into_iter().map(|(i, j, link)| Match {
        pinned: pick(i, &all_old),
        current: pick(j, &all_new),
        link,
    });
    groups.collect()
}

impl<'a> Side<'a> {
    fn new(analysis: &'a Analysis) -> Self {
        let mut units = Vec::new();
        for (i, finding) in all(analysis).enumerate() {
            let near = i >= analysis.findings.len();
            let mut add = |cost_ms: f64, what: What<'a>| {
                units.push(Unit {
                    finding: i,
                    near,
                    cost_ms,
                    what,
                });
            };
            match &finding.evidence {
                _ if finding.kind == Kind::SchemaLookups => add(finding.cost_ms, What::Only(finding.kind)),
                Evidence::Queries(queries) => {
                    for row in &queries.statements {
                        let what = What::Statement {
                            row,
                            repeats: finding.kind != Kind::SlowQuery,
                            in_called_site: queries.in_called_site,
                            place: &finding.place,
                        };
                        add(row.total_ms, what);
                    }
                }
                Evidence::Template(template) => {
                    let Place::Template { name, .. } = &finding.place else {
                        continue;
                    };
                    let (engine, part) = (&template.engine, &template.part);
                    add(finding.cost_ms, What::Template { engine, part, name });
                }
                Evidence::Files(_) => add(finding.cost_ms, What::Only(finding.kind)),
                Evidence::Http(call) => {
                    let address = call.url.split(['?', '#']).next().unwrap_or_default();
                    let what = What::Call {
                        method: &call.method,
                        address: without_numbers(address),
                        failed: finding.kind == Kind::FailedHttpCall,
                    };
                    add(finding.cost_ms, what);
                }
                Evidence::Error(error) => {
                    let what = What::Error {
                        exception: &error.exception,
                        message: without_numbers(&error.message),
                        place: &finding.place,
                    };
                    add(finding.cost_ms, what);
                }
                Evidence::Gap { before, after } => add(finding.cost_ms, What::Gap { before, after }),
            }
        }
        Self { analysis, units }
    }

    fn has_template(&self, name: &str) -> bool {
        let mut works = self.analysis.tree.works.iter();
        works.any(|work| work.layer == Layer::Templates && work.detail == name)
    }
}

/// Words with a digit in them differ from one request to another: the ID of a record, a hash.
fn without_numbers(text: &str) -> String {
    let words = text.split_inclusive(|c: char| !c.is_alphanumeric());
    let words = words.map(|word| {
        let end = word.trim_start_matches(char::is_alphanumeric);
        if word.contains(|c: char| c.is_ascii_digit()) {
            format!("#{end}")
        } else {
            word.to_owned()
        }
    });
    words.collect()
}

fn is_about(a: f64, b: f64) -> bool {
    (a - b).abs() <= a.max(b) * limits::CHANGED_SHARE
}

fn likeness(old: &Side, a: &Unit, new: &Side, b: &Unit) -> Option<Link> {
    match (&a.what, &b.what) {
        (What::Only(a), What::Only(b)) => (a == b).then_some(Link::Same),
        (What::Statement { .. }, What::Statement { .. }) => statements(a, b),
        (
            What::Template { engine, part, name },
            What::Template {
                engine: other_engine,
                part: other_part,
                name: other,
            },
        ) => {
            let renamed = || !new.has_template(name) && !old.has_template(other);
            match (engine, part) == (other_engine, other_part) {
                true if name == other => Some(Link::Same),
                true if renamed() => Some(Link::Unsure),
                _ => None,
            }
        }
        (
            What::Call {
                method,
                address,
                failed,
            },
            What::Call {
                method: other_method,
                address: other,
                failed: other_failed,
            },
        ) => {
            let link = if failed == other_failed {
                Link::Same
            } else {
                Link::Unsure
            };
            ((method, address) == (other_method, other)).then_some(link)
        }
        (
            What::Error {
                exception,
                message,
                place,
            },
            What::Error {
                exception: other_exception,
                message: other,
                place: other_place,
            },
        ) => match exception == other_exception {
            true if message == other => Some(Link::Same),
            true if matches!(place, Place::Code { .. }) && place == other_place => Some(Link::Alike),
            _ => None,
        },
        (
            What::Gap { before, after },
            What::Gap {
                before: other_before,
                after: other_after,
            },
        ) => match (before == other_before, after == other_after) {
            (true, true) => Some(Link::Same),
            (false, false) => is_about(a.cost_ms, b.cost_ms).then_some(Link::Unsure),
            _ => Some(Link::IfEqual),
        },
        _ => None,
    }
}

fn statements(a: &Unit, b: &Unit) -> Option<Link> {
    let (
        What::Statement {
            row,
            repeats,
            in_called_site,
            place,
        },
        What::Statement {
            row: other,
            repeats: other_repeats,
            in_called_site: other_site,
            place: other_place,
        },
    ) = (&a.what, &b.what)
    else {
        return None;
    };
    if in_called_site != other_site {
        return None;
    }
    let is_loop = |row: &StatementRuns| row.all_runs as f64 >= limits::REPEATED_QUERY as f64 * limits::NEAR;
    // Of a loop that is fixed, the statement can still run a few times.
    let still_there = |loops: &StatementRuns, rest: &StatementRuns| {
        is_loop(rest) || rest.all_runs > 1 && rest.all_ms >= loops.all_ms * limits::STILL_THERE
    };
    if row.normalized == other.normalized {
        return match (repeats, other_repeats) {
            (false, false) => Some(Link::Same),
            (true, true) if a.near && !b.near => still_there(other, row).then_some(Link::Same),
            (true, true) if b.near && !a.near => still_there(row, other).then_some(Link::Same),
            (true, true) => Some(Link::Same),
            (true, false) => still_there(row, other).then_some(Link::Unsure),
            (false, true) => still_there(other, row).then_some(Link::Unsure),
        };
    }
    let same_table =
        row.table.is_some() && row.table == other.table && sql::verb(&row.normalized) == sql::verb(&other.normalized);
    let same_kind = repeats == other_repeats && (!repeats || is_loop(row) && is_loop(other));
    if !same_table || !same_kind {
        return None;
    }
    let same_place = place == other_place || matches!(place, Place::Unknown) || matches!(other_place, Place::Unknown);
    let same_rows = sql::core(&row.normalized).eq_ignore_ascii_case(sql::core(&other.normalized));
    let as_often = !repeats || is_about(row.count as f64, other.count as f64);
    Some(if same_place && same_rows && as_often {
        Link::Alike
    } else {
        Link::Unsure
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_make_no_other_message() {
        let same = |a: &str, b: &str| without_numbers(a) == without_numbers(b);
        assert!(same("No result for [Post] 41", "No result for [Post] 4182"));
        assert!(same(
            "https://api.test/v1/orders/7f3a/lines",
            "https://api.test/v1/orders/81bc/lines"
        ));
        assert!(!same("No result for [Post] 41", "No result for [Page] 41"));
        assert!(!same("https://api.test/orders", "https://api.test/orders/1"));
    }

    #[test]
    fn the_core_of_a_statement_is_which_rows_it_is_about() {
        let same = |a: &str, b: &str| sql::core(a) == sql::core(b);
        let plain = "select * from `authors` where `id` = ?";
        assert!(same(plain, "select `id`, `name` from `authors` where `id` = ?"));
        assert!(same(
            plain,
            "select * from `authors` where `id` = ? order by `name` limit ?"
        ));
        assert!(same(
            plain,
            "select (select count(*) from `posts` limit ?) as `n` from `authors` where `id` = ?"
        ));
        assert!(!same(plain, "select * from `authors` where `slug` = ?"));
        assert_eq!(sql::core("update `a` set `b` = ?"), "update `a` set `b` = ?");
        assert_eq!(sql::core("limit"), "");
    }
}
