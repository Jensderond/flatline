//! The analysis as text.

pub mod functions;
pub mod pages;

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use flatline_core::texts::{self, count, counted, percent, size, time};
use flatline_core::{
    Analysis, Comparison, Evidence, Finding, Finished, Kind, ListItem, Load, Place, Project, QueryChange, Row, Tree,
    Unit, What, shorten,
};

/// A closed pipe, as in `flatline inspect … | head`, is no error.
pub fn to_stdout(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// Also when nobody can read it any more, as after closing the terminal: that is no other end than the one it tells about.
pub fn to_stderr(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

/// `of_page`: they are all loads of one page.
pub fn requests(found: &[Finished], of_page: bool) -> String {
    let mut out = String::new();
    // Writing to a String can't fail.
    let _ = write_requests(&mut out, found, of_page);
    out.trim_end().to_owned()
}

fn write_requests(out: &mut String, found: &[Finished], of_page: bool) -> std::fmt::Result {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    writeln!(
        out,
        "{:<32}  {:>7}  {:>6}  {:>8}  Request",
        "Trace ID", "Time", "Status", "Age"
    )?;
    for one in found {
        let request = &one.request;
        let status = request.status.map(|status| status.to_string()).unwrap_or_default();
        let seconds = (now.as_secs()).saturating_sub(request.started_at_ms / 1000);
        let age = age(seconds);
        writeln!(
            out,
            "{:<32}  {:>7}  {status:>6}  {age:>8}  {} {}{}",
            request.trace_id,
            time(one.duration_ms),
            request.method,
            request.full_address(),
            if request.page_load { "" } else { "  [background]" }
        )?;
    }
    if of_page && found.len() > 1 {
        let mut times: Vec<f64> = found.iter().map(|one| one.duration_ms).collect();
        times.sort_by(f64::total_cmp);
        writeln!(out, "\n{}", spread(&times))?;
    }
    Ok(())
}

pub fn age(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86_400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// `5 loads: 270 ms to 320 ms, the middle one 286 ms`. From quick to slow.
pub fn spread(times: &[f64]) -> String {
    match times {
        [only] => time(*only),
        _ => format!(
            "{} loads: {} to {}, the middle one {}",
            times.len(),
            time(times[0]),
            time(times[times.len() - 1]),
            time(times[(times.len() - 1) / 2])
        ),
    }
}

pub fn times(loads: &[Load]) -> Vec<f64> {
    loads.iter().map(|load| load.duration_ms).collect()
}

/// Each side with all its loads.
pub fn comparison(sides: [(&Analysis, &[Load]); 2], result: &Comparison, queries: &[QueryChange]) -> String {
    let mut out = String::new();
    let _ = write_comparison(&mut out, sides, result, queries);
    out.trim_end().to_owned()
}

fn write_comparison(
    out: &mut String,
    sides: [(&Analysis, &[Load]); 2],
    result: &Comparison,
    queries: &[QueryChange],
) -> std::fmt::Result {
    let [(before, _), (after, _)] = sides;
    writeln!(out, "{} {}\n", after.request.method, after.request.full_address())?;
    for (name, (side, loads)) in ["Before", "After"].iter().zip(sides) {
        writeln!(out, "{name:<7} {}  {}", side.request.trace_id, spread(&times(loads)))?;
    }
    writeln!(out, "\n{}", result.opening())?;
    let status = before
        .request
        .status
        .filter(|status| *status >= 400 && after.request.status == Some(*status));
    if let Some(status) = status {
        writeln!(out, "Both answer with status {status}, so this is about an error page.")?;
    }
    if let Some(values) = &result.other_values {
        writeln!(out, "{values}")?;
    }
    writeln!(out, "{}\n", result.note)?;
    for figure in &result.figures {
        let say = |value: Option<f64>| match value {
            None => "not measured".to_owned(),
            Some(value) => match figure.unit {
                Unit::Ms => time(value),
                Unit::Count => count(value as usize),
                Unit::Bytes => size(value as u64),
            },
        };
        let change = figure.change.map(|change| format!("  {:+.0}%", change * 100.0));
        writeln!(
            out,
            "  {:<13} {:>12} → {}{}",
            figure.name,
            say(figure.pinned),
            say(figure.current),
            change.unwrap_or_default()
        )?;
        if figure.name == "Queries" && before.totals.schema_queries + after.totals.schema_queries > 0 {
            writeln!(
                out,
                "  {:<13} {:>12} → {}",
                "  of which dev",
                count(before.totals.schema_queries),
                count(after.totals.schema_queries)
            )?;
        }
    }
    if !result.changes.is_empty() {
        writeln!(out, "\nFindings")?;
    }
    for change in &result.changes {
        let was: Vec<&Finding> = change.pinned.iter().map(|i| &before.findings[*i]).collect();
        let now: Vec<&Finding> = change.current.iter().map(|i| &after.findings[*i]).collect();
        let Some(finding) = now.first().or(was.first()) else {
            continue;
        };
        let word = match change.what {
            What::Gone => "gone",
            What::Better => "better",
            What::New => "new",
            What::Worse => "worse",
            What::Same => "same",
        };
        let runs = |findings: &[&Finding]| match findings.iter().map(|finding| finding.count).sum::<usize>() {
            0 => "–".to_owned(),
            n => format!("{}×", count(n)),
        };
        let cost = |ms: Option<f64>| ms.map_or("–".to_owned(), time);
        let [cost_was, cost_now] = match change.bytes {
            Some(bytes) => bytes.map(size),
            None => [change.pinned_ms, change.current_ms].map(cost),
        };
        writeln!(
            out,
            "  {word:<7} {cost_was:>7} → {cost_now:<7} {:>7} → {:<7} {}{}{}",
            runs(&was),
            runs(&now),
            finding.kind.label(),
            if change.dev { " [dev]" } else { "" },
            subject_and_place(finding)
        )?;
    }
    write_queries(out, queries)
}

/// Which queries came, went, or ran more or less often.
pub fn write_queries(out: &mut String, queries: &[QueryChange]) -> std::fmt::Result {
    const QUERIES: usize = 10;
    if queries.is_empty() {
        return Ok(());
    }
    writeln!(out, "\nQueries that ran more or less often")?;
    for change in queries.iter().take(QUERIES) {
        let runs = |n: usize| {
            if n == 0 {
                "–".to_owned()
            } else {
                format!("{}×", count(n))
            }
        };
        let sql = one_line(&change.sql, 140);
        writeln!(out, "  {:>7} → {:<7} {sql}", runs(change.before), runs(change.after))?;
    }
    if queries.len() > QUERIES {
        writeln!(out, "  … {} more, all of them with --json", queries.len() - QUERIES)?;
    }
    Ok(())
}

/// SQL without its long lists, cut off after so many letters.
fn one_line(sql: &str, most: usize) -> String {
    let words: Vec<&str> = sql.split_whitespace().collect();
    shorten(&words.join(" "))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(most)
        .collect()
}

/// `trace`: also the timeline.
pub fn report(project: &Project, analysis: &Analysis, trace: bool) -> String {
    let mut out = String::new();
    let _ = write_report(&mut out, project, analysis, trace);
    out.trim_end().to_owned()
}

fn write_report(out: &mut String, project: &Project, analysis: &Analysis, trace: bool) -> std::fmt::Result {
    let (request, totals) = (&analysis.request, &analysis.totals);
    let status = request
        .status
        .map_or("no status".to_owned(), |status| status.to_string());
    writeln!(
        out,
        "{} {}  → {status}{}",
        request.method,
        request.full_address(),
        if request.partial { "  (incomplete)" } else { "" }
    )?;
    if request.partial {
        writeln!(
            out,
            "Incomplete: parts of this trace are missing. The request is still running, it broke off, or a part got lost.\nSo the figures can be too low, and Flatline doesn’t say what a fix saves. Load the page again to be sure."
        )?;
    }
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
        match totals.schema_queries {
            0 => counted(totals.queries, "query", "queries"),
            dev => format!("{} ({} [dev])", counted(totals.queries, "query", "queries"), count(dev)),
        },
        counted(totals.spans, "span", "spans")
    )?;
    match &totals.templates {
        Some(templates) => write!(out, ", {}", counted(templates.renders, "template", "templates"))?,
        None => write!(out, ", templates not measured")?,
    }
    match &totals.files {
        Some(files) => write!(out, ", {}", counted(files.lookups, "file lookup", "file lookups"))?,
        None => write!(out, ", file lookups not measured")?,
    }
    match &totals.answer {
        Some(answer) if answer.html => writeln!(out, ", {} of HTML", size(answer.bytes))?,
        Some(answer) => writeln!(out, ", an answer of {}", size(answer.bytes))?,
        None => writeln!(out)?,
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
        let mut number = 0;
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
                ListItem::Finding(finding) => {
                    number += 1;
                    write_finding(out, finding, number)?;
                }
            }
        }
        let whole = analysis
            .findings
            .iter()
            .any(|finding| finding.kind == Kind::MissingFilePage);
        writeln!(
            out,
            "\nCosts don’t overlap: a template’s time leaves out its queries, calls and file lookups. What fixes save at most can.{}",
            if whole {
                " Only a full page for a missing file is the whole request, with the others in it."
            } else {
                ""
            }
        )?;
        writeln!(out, "Prompt for a finding: add --prompt and its number.")?;
    }
    write_templates(out, analysis)?;
    if !trace {
        return Ok(());
    }

    writeln!(out, "\nTrace")?;
    write_rows(out, &analysis.tree, &analysis.tree.fold_spans(analysis.tree.tops()), 1)
}

/// Also those that are no finding: together they show where the time in templates goes.
fn write_templates(out: &mut String, analysis: &Analysis) -> std::fmt::Result {
    const TEMPLATES: usize = 8;
    let Some(templates) = analysis.templates.as_ref().filter(|templates| !templates.is_empty()) else {
        return Ok(());
    };
    writeln!(
        out,
        "\nTemplates by their own time, without queries and what they render"
    )?;
    for template in templates.iter().take(TEMPLATES) {
        let part = match template.part.as_str() {
            "" | "render" => String::new(),
            part => format!(" [{part}]"),
        };
        writeln!(
            out,
            "  {:>8} {:>7}  {}{part}",
            time(template.own_ms),
            format!("{}×", count(template.count)),
            template.name
        )?;
    }
    Ok(())
}

/// `: users, posts (in card.twig)`, as far as there is something to say.
fn subject_and_place(finding: &Finding) -> String {
    about(&finding.subject, &finding.place)
}

pub fn about(subject: &str, place: &Place) -> String {
    let subject = if subject.is_empty() {
        String::new()
    } else {
        format!(": {subject}")
    };
    match place {
        Place::Unknown => subject,
        place => format!("{subject} ({place})"),
    }
}

fn write_finding(out: &mut String, finding: &Finding, number: usize) -> std::fmt::Result {
    let mark = if finding.alarm { "!" } else { " " };
    let dev = if finding.dev { " [dev]" } else { "" };
    let times = if finding.count > 1 {
        format!(" {}×", count(finding.count))
    } else {
        String::new()
    };
    let share = match finding.kind {
        Kind::LargePage => String::new(),
        _ => percent(finding.share),
    };
    writeln!(
        out,
        "\n{:>3}. {mark} {:>8} {:>4}  {}{dev}{times}{}",
        number,
        texts::cost(finding),
        share,
        finding.kind.label(),
        subject_and_place(finding)
    )?;
    if let Evidence::Queries(queries) = &finding.evidence {
        for row in queries.statements.iter().take(5) {
            let sql = one_line(&row.sql, 160);
            writeln!(out, "      {}× {}: {sql}", count(row.count), time(row.total_ms))?;
        }
    }
    if let Evidence::Files(files) = &finding.evidence {
        for path in files.top_paths.iter().filter(|path| path.count > 1).take(5) {
            let by = path.template.as_ref().map(|name| format!(" (in {name})"));
            writeln!(
                out,
                "      {}× {}{}",
                count(path.count),
                path.path,
                by.unwrap_or_default()
            )?;
        }
    }
    writeln!(out, "      {}", format!("{} {}", finding.why, finding.gain).trim_end())?;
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
