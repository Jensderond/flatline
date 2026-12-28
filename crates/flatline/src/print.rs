//! The analysis as text.

use std::fmt::Write as _;
use std::io::Write as _;

use flatline_core::texts::{self, count, counted, percent, time};
use flatline_core::{Analysis, Evidence, Finding, ListItem, Project, Row, Tree, shorten};

/// A closed pipe, as in `flatline inspect … | head`, is no error.
pub fn to_stdout(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

pub fn report(project: &Project, analysis: &Analysis) -> String {
    let mut out = String::new();
    // Writing to a String can't fail.
    let _ = write_report(&mut out, project, analysis);
    out
}

fn write_report(out: &mut String, project: &Project, analysis: &Analysis) -> std::fmt::Result {
    let (request, totals) = (&analysis.request, &analysis.totals);
    let status = request
        .status
        .map_or("no status".to_owned(), |status| status.to_string());
    writeln!(
        out,
        "{} {}  → {status}{}",
        request.method,
        request.address(),
        if request.partial { "  (incomplete)" } else { "" }
    )?;
    if let Some(url) = project.trace_url(&request.trace_id) {
        writeln!(out, "{url}")?;
    }
    if analysis.too_large.is_some() {
        writeln!(
            out,
            "\n{}  {}\n\n{}",
            time(totals.duration_ms),
            texts::spans(analysis),
            texts::TOO_LARGE
        )?;
        return writeln!(out, "{}", texts::too_large(analysis).join("\n"));
    }
    write!(
        out,
        "\n{}  {}, {}",
        time(totals.duration_ms),
        counted(totals.queries, "query", "queries"),
        counted(totals.spans, "span", "spans")
    )?;
    match &totals.templates {
        Some(templates) => write!(out, ", {}", counted(templates.renders, "template", "templates"))?,
        None => write!(out, ", templates not measured")?,
    }
    match &totals.files {
        Some(files) => writeln!(out, ", {}", counted(files.lookups, "file lookup", "file lookups"))?,
        None => writeln!(out, ", file lookups not measured")?,
    }
    if let Some(missing) = totals
        .templates
        .as_ref()
        .map(|templates| templates.unmeasured)
        .filter(|missing| *missing > 0)
    {
        writeln!(
            out,
            "{} templates couldn’t be measured separately. Their time is in the template that started them.",
            count(missing)
        )?;
    }
    writeln!(out)?;
    for row in &analysis.layers {
        let name = row.layer.name();
        match row.time {
            Some(share) => writeln!(
                out,
                "  {name:<10} {:>4}  {}",
                format!("{}%", share.percent),
                time(share.ms)
            )?,
            None => writeln!(out, "  {name:<10}    not measured")?,
        }
    }

    if analysis.findings.is_empty() {
        writeln!(out, "\nNo findings. Checked:")?;
        for check in &analysis.checks {
            writeln!(out, "  {:<26} {:<26} {}", check.what, check.limit, check.this_request)?;
        }
    } else {
        writeln!(out, "\nFindings")?;
        for item in analysis.list() {
            match item {
                ListItem::Group(group) => writeln!(
                    out,
                    "\n  {}  {} ({}), {} renders",
                    group.template,
                    time(group.cost_ms),
                    percent(group.share),
                    count(group.renders)
                )?,
                ListItem::Finding(finding) => write_finding(out, finding)?,
            }
        }
    }

    writeln!(out, "\nTrace")?;
    write_rows(out, &analysis.tree, &analysis.tree.fold_spans(analysis.tree.tops()), 1)
}

fn write_finding(out: &mut String, finding: &Finding) -> std::fmt::Result {
    let mark = if finding.alarm { "!" } else { " " };
    let dev = if finding.dev { " [dev]" } else { "" };
    let times = if finding.count > 1 {
        format!(" {}×", count(finding.count))
    } else {
        String::new()
    };
    let subject = if finding.subject.is_empty() {
        String::new()
    } else {
        format!(": {}", finding.subject)
    };
    writeln!(
        out,
        "\n{mark} {:>8} {:>4}  {}{dev}{times}{subject} ({})",
        time(finding.cost_ms),
        percent(finding.share),
        finding.kind.label(),
        finding.place
    )?;
    if let Evidence::Queries(queries) = &finding.evidence {
        for row in queries.statements.iter().take(5) {
            let sql: String = shorten(&row.sql).chars().take(160).collect();
            writeln!(out, "      {}× {}: {sql}", count(row.count), time(row.total_ms))?;
        }
    }
    writeln!(out, "      {} {}", finding.why, finding.gain)?;
    for fix in &finding.fixes {
        writeln!(out, "      → {fix}")?;
    }
    Ok(())
}

/// The first levels of the timeline, the largest rows only.
fn write_rows(out: &mut String, tree: &Tree, rows: &[Row], depth: usize) -> std::fmt::Result {
    const DEPTH: usize = 5;
    const ROWS: usize = 8;
    let mut largest: Vec<&Row> = rows.iter().collect();
    largest.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    largest.truncate(ROWS);
    for row in rows
        .iter()
        .filter(|row| largest.iter().any(|shown| std::ptr::eq(*shown, *row)))
    {
        let times = if row.count > 1 {
            format!("{}× ", count(row.count))
        } else {
            String::new()
        };
        let label: String = tree.works[row.work as usize].label.chars().take(90).collect();
        writeln!(
            out,
            "{:>9} {:>9}  {}{times}{label}",
            time(row.start_ms),
            time(row.ms),
            "  ".repeat(depth - 1)
        )?;
        if depth < DEPTH {
            write_rows(out, tree, &tree.fold(&row.spans), depth + 1)?;
        }
    }
    if rows.len() > ROWS {
        writeln!(
            out,
            "{:>20} {}… {} smaller rows",
            "",
            "  ".repeat(depth - 1),
            rows.len() - ROWS
        )?;
    }
    Ok(())
}
