//! Which findings of two requests are about the same problem.

use crate::analysis::{Analysis, Layer};
use crate::finding::{Evidence, Finding, Kind, Place};
use crate::limits;
use crate::sql;

/// Findings that belong together. One of the two sides can be empty.
pub(crate) struct Match<'a> {
    pub pinned: Vec<&'a Finding>,
    pub current: Vec<&'a Finding>,
}

/// A finding, or one statement of a loop.
struct Part {
    /// Index in the findings, with those under the limits after the others.
    finding: usize,
    cost_ms: f64,
    /// Equal for the same problem.
    key: String,
    /// Equal when it can be the same problem in another form. Then it also has to take about as long.
    form: Option<String>,
}

fn all(analysis: &Analysis) -> impl Iterator<Item = &Finding> {
    analysis.findings.iter().chain(&analysis.near)
}

/// Every finding of both is in one of these. A loop can share statements with several loops of the other request, and
/// then all of those belong together.
pub(crate) fn find<'a>(pinned: &'a Analysis, current: &'a Analysis) -> Vec<Match<'a>> {
    let (old, new) = (parts(pinned, current), parts(current, pinned));
    let mut links: Vec<(usize, usize)> = Vec::new();
    let mut forms: Vec<(usize, usize)> = Vec::new();
    for (i, a) in old.iter().enumerate() {
        for (j, b) in new.iter().enumerate() {
            if a.key == b.key {
                links.push((i, j));
            } else if a.form.is_some() && a.form == b.form && times(a, b) <= limits::COMPARABLE {
                forms.push((i, j));
            }
        }
    }
    // Each part has one other form at most: what looks most like it.
    forms.sort_by(|a, b| times(&old[a.0], &new[a.1]).total_cmp(&times(&old[b.0], &new[b.1])));
    for (i, j) in forms {
        if links.iter().all(|link| link.0 != i && link.1 != j) {
            links.push((i, j));
        }
    }

    let (all_old, all_new): (Vec<&Finding>, Vec<&Finding>) = (all(pinned).collect(), all(current).collect());
    // Every finding starts in a group of its own, and each link makes one group of two.
    let mut groups: Vec<usize> = (0..all_old.len() + all_new.len()).collect();
    for (i, j) in links {
        let (to, from) = (groups[old[i].finding], groups[all_old.len() + new[j].finding]);
        groups
            .iter_mut()
            .filter(|group| **group == from)
            .for_each(|group| *group = to);
    }
    let (old_groups, new_groups) = groups.split_at(all_old.len());
    let members = |group: usize, groups: &[usize], all: &[&'a Finding]| -> Vec<&'a Finding> {
        let found = groups.iter().zip(all).filter(|(other, _)| **other == group);
        found.map(|(_, finding)| *finding).collect()
    };
    let found = (0..groups.len()).map(|group| Match {
        pinned: members(group, old_groups, &all_old),
        current: members(group, new_groups, &all_new),
    });
    found
        .filter(|found| !found.pinned.is_empty() || !found.current.is_empty())
        .collect()
}

/// How many times as long the longest of the two takes.
fn times(a: &Part, b: &Part) -> f64 {
    a.cost_ms.max(b.cost_ms) / a.cost_ms.min(b.cost_ms).max(f64::MIN_POSITIVE)
}

fn parts(analysis: &Analysis, other: &Analysis) -> Vec<Part> {
    let mut parts = Vec::new();
    for (i, finding) in all(analysis).enumerate() {
        let mut add = |cost_ms: f64, key: &[&str], form: Option<String>| {
            parts.push(Part {
                finding: i,
                cost_ms,
                key: key.join("\n"),
                form,
            });
        };
        match &finding.evidence {
            Evidence::Queries(queries) if !matches!(finding.kind, Kind::SchemaLookups | Kind::TableCheck) => {
                let site = if queries.in_called_site { "called site" } else { "page" };
                let kind = if finding.kind == Kind::SlowQuery {
                    "slow"
                } else {
                    "loop"
                };
                for row in &queries.statements {
                    let verb = sql::verb(&row.normalized);
                    let form = row.table.as_ref();
                    let form = form.map(|table| format!("{kind} {site} {verb:?} {table} {:?}", finding.place));
                    add(row.total_ms, &["query", site, &row.normalized], form);
                }
            }
            Evidence::Template(template) => {
                let Place::Template { name, .. } = &finding.place else {
                    continue;
                };
                let (engine, part) = (template.engine.as_str(), template.part.as_str());
                // Renamed: the other request has nothing of this name.
                let form = (!has_template(other, name)).then(|| format!("template {engine} {part}"));
                add(finding.cost_ms, &["template", engine, part, name], form);
            }
            Evidence::Http(call) => {
                let address = without_numbers(call.url.split(['?', '#']).next().unwrap_or_default());
                add(finding.cost_ms, &[finding.kind.label(), &call.method, &address], None);
            }
            Evidence::Error(error) => {
                let message = without_numbers(&error.message);
                let origin = error.origin.as_deref().unwrap_or_default();
                add(finding.cost_ms, &["error", &error.exception, &message, origin], None);
            }
            // All of the request together: queries that come or go only cut it in other pieces.
            _ => add(finding.cost_ms, &[finding.kind.label()], None),
        }
    }
    parts
}

fn has_template(analysis: &Analysis, name: &str) -> bool {
    let mut works = analysis.tree.works.iter();
    works.any(|work| work.layer == Layer::Templates && work.detail == name)
}

/// Words with a digit in them differ from one request to another: the ID of a record, a hash.
pub(crate) fn without_numbers(text: &str) -> String {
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
}
