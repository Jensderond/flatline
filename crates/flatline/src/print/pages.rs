//! Several pages at once as text.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use flatline_core::texts::{count, counted, percent, size, time};
use flatline_core::{
    AllPages, Analysis, ChangeTotal, CountChange, Counted, Kind, Place, Rollup, SetList, Total, Unit, Verdict, What,
    in_turns, limits,
};

use super::{about, age, spread, times, write_queries};
use crate::ask::{Loads, Pair};
use crate::pages::{LeftOut, SetPair, loads_left_out, name as page_name};

/// At most this many rows of what is long; `--json` has all.
const ROWS: usize = 12;

fn finished(result: std::fmt::Result, out: String) -> String {
    debug_assert!(result.is_ok(), "writing to a String can’t fail");
    out.trim_end().to_owned()
}

fn write_left_out(out: &mut String, left_out: &[LeftOut]) -> std::fmt::Result {
    if left_out.is_empty() {
        return Ok(());
    }
    writeln!(out, "\nLeft out")?;
    for one in left_out {
        writeln!(out, "  {}: {}", one.page(), one.why)?;
    }
    Ok(())
}

fn write_loads_left_out(out: &mut String, left_out: &[LeftOut]) -> std::fmt::Result {
    if !left_out.is_empty() {
        writeln!(out, "\nLoads left out")?;
    }
    for one in left_out.iter().take(ROWS) {
        writeln!(out, "  {}: {}", one.page(), one.why)?;
    }
    write_more(out, left_out.len())
}

fn write_more(out: &mut String, all: usize) -> std::fmt::Result {
    if all > ROWS {
        writeln!(out, "  … {} more, all of them with --json", count(all - ROWS))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- summary

pub fn summary(project: &str, pages: &[Analysis], rollup: &Rollup, left_out: &[LeftOut]) -> String {
    let mut out = String::new();
    let result = write_summary(&mut out, project, pages, rollup, left_out);
    finished(result, out)
}

fn write_summary(
    out: &mut String,
    project: &str,
    pages: &[Analysis],
    rollup: &Rollup,
    left_out: &[LeftOut],
) -> std::fmt::Result {
    let whole: f64 = pages.iter().map(|page| page.totals.duration_ms).sum();
    writeln!(
        out,
        "{}, one load of each: {} together\n",
        counted(pages.len(), "page", "pages"),
        time(whole)
    )?;
    if rollup.findings.is_empty() {
        writeln!(out, "No findings on any of them.")?;
    } else {
        writeln!(out, "Findings on all pages together")?;
    }
    for total in rollup.findings.iter().take(ROWS) {
        let cost = match total.bytes {
            Some(bytes) => size(bytes),
            None => time(total.cost_ms),
        };
        let share = match total.bytes {
            Some(_) => String::new(),
            None => percent(total.cost_ms / whole.max(f64::MIN_POSITIVE)),
        };
        let mark = if total.dev {
            " [dev]"
        } else if total.framework {
            " [mostly not your code]"
        } else {
            ""
        };
        writeln!(
            out,
            "  {cost:>8} {share:>4} {:>8}  {:>9}  {}{mark}{}",
            format!("{}×", count(total.count)),
            counted(total.pages, "page", "pages"),
            total.kind.label(),
            subject_and_place(total)
        )?;
        let worst = &pages[total.worst.0].request;
        writeln!(out, "  {:>35}most on {}", "", page_name(worst))?;
    }
    write_more(out, rollup.findings.len())?;
    if !rollup.templates.is_empty() {
        writeln!(
            out,
            "\nTemplates by their own time, as far as they are among the most expensive of a page"
        )?;
        for template in rollup.templates.iter().take(ROWS) {
            writeln!(
                out,
                "  {:>8} {:>4} {:>8}  {:>9}  {}",
                time(template.own_ms),
                percent(template.own_ms / whole.max(f64::MIN_POSITIVE)),
                format!("{}×", count(template.count)),
                counted(template.pages, "page", "pages"),
                template.name
            )?;
        }
        write_more(out, rollup.templates.len())?;
    }
    if !rollup.files.is_empty() {
        writeln!(
            out,
            "\nFiles of this site that are read again and again, and who looks them up most"
        )?;
        for file in rollup.files.iter().take(ROWS) {
            writeln!(
                out,
                "  {:>13} {:>8}  {:>9}  {} ({})",
                "",
                format!("{}×", count(file.reads)),
                counted(file.pages, "page", "pages"),
                file.path,
                file.template.as_deref().unwrap_or("outside templates")
            )?;
        }
        write_more(out, rollup.files.len())?;
    }
    write_left_out(out, left_out)?;
    writeln!(
        out,
        "\nMore about one page: flatline inspect {project} <page> --findings"
    )
}

/// Of file lookups the place is another one on every page.
fn subject_and_place(total: &Total) -> String {
    match total.kind {
        Kind::ManyFileLookups | Kind::LargePage => String::new(),
        _ => about(&total.subject, &total.place),
    }
}

// ---------------------------------------------------------------- saved sets

pub fn saved(project: &str, name: &str, pages: &[Loads], left_out: &[LeftOut]) -> String {
    let mut out = String::new();
    let result = write_saved(&mut out, project, name, pages, left_out);
    finished(result, out)
}

fn write_saved(out: &mut String, project: &str, name: &str, pages: &[Loads], left_out: &[LeftOut]) -> std::fmt::Result {
    writeln!(out, "Saved {name}: {}\n", counted(pages.len(), "page", "pages"))?;
    for page in pages {
        writeln!(
            out,
            "  {}  {}",
            page_name(&page.middle.request),
            spread(&times(&page.loads))
        )?;
    }
    write_left_out(out, left_out)?;
    write_loads_left_out(out, &loads_left_out(pages))?;
    writeln!(
        out,
        "\nLoad the same pages again after the change, and then:\n  flatline compare {project} {name}"
    )
}

pub fn sets(project: &str, list: &SetList) -> String {
    let mut out = String::new();
    let sets = &list.sets;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let widest = sets.iter().map(|set| set.name.len()).max().unwrap_or(0).max(4);
    let mut result = writeln!(
        out,
        "{:<widest$}  {:>5}  {:>5}  {:>5}  {:>7}",
        "Name", "Age", "Pages", "Loads", "Size"
    );
    for set in sets {
        result = result.and(writeln!(
            out,
            "{:<widest$}  {:>5}  {:>5}  {:>5}  {:>7}",
            set.name,
            age(now.saturating_sub(set.saved_at_ms / 1000)),
            count(set.pages),
            count(set.loads),
            size(set.bytes)
        ));
    }
    for name in &list.damaged {
        result = result.and(writeln!(
            out,
            "{name} is damaged. Remove it with: flatline sets {project} --remove {name}"
        ));
    }
    finished(result, out)
}

// ---------------------------------------------------------------- two sets

pub fn comparison(pair: &SetPair) -> String {
    // The table says nothing more about one page than its own comparison.
    if let [page] = pair.pages.as_slice()
        && pair.left_out.is_empty()
    {
        return page.text();
    }
    let mut out = String::new();
    let result = write_comparison(&mut out, pair);
    finished(result, out)
}

/// The whole of it, and then of each page.
pub fn verdict(pair: &SetPair) -> String {
    let each = each_page(pair);
    match pair.all_pages() {
        Some(together) if together.ratios.len() >= limits::ROUNDS && pair.pages.len() > 1 => {
            format!("{}\n{each}", all_pages(&together))
        }
        _ => each,
    }
}

/// `The typical page is faster: in all 6 rounds, by about 2.4% (3.1 ms).`
fn all_pages(together: &AllPages) -> String {
    let all = together.ratios.len();
    let (word, change) = match together.verdict {
        Verdict::Faster => ("faster", -together.change),
        Verdict::Slower => ("slower", together.change),
        _ => {
            let faster = together.ratios.iter().filter(|ratio| **ratio < 1.0).count();
            return format!(
                "No clear difference for the typical page: it changed by {:+.1}%, and was faster in {faster} of {all} rounds.",
                together.change * 100.0
            );
        }
    };
    // Pages that take long can go the other way.
    let same_way = together.change_ms * together.change > 0.0;
    let ms = if same_way {
        format!(" ({})", time(together.change_ms.abs()))
    } else {
        String::new()
    };
    format!(
        "The typical page is {word}: in all {all} rounds, by about {:.1}%{ms}.",
        change * 100.0
    )
}

/// `Faster on 3 of 14 pages, slower on none.`
fn each_page(pair: &SetPair) -> String {
    let all = pair.pages.len();
    let of = |verdict: Verdict| pair.pages.iter().filter(|page| page.result.verdict == verdict).count();
    let none_or = |n: usize| if n == 0 { "none".to_owned() } else { count(n) };
    let mut said = match (of(Verdict::Faster), of(Verdict::Slower)) {
        (0, 0) => format!(
            "No clear difference in time on any of {}",
            counted(all, "page", "pages")
        ),
        (faster, 0) => format!(
            "Faster on {} of {}, slower on none",
            count(faster),
            counted(all, "page", "pages")
        ),
        (faster, slower) => format!(
            "Slower on {} of {}, faster on {}",
            count(slower),
            counted(all, "page", "pages"),
            none_or(faster)
        ),
    };
    // The typical page can be faster while these aren't, so they have a name here.
    let slower = pair.pages.iter().filter(|page| page.result.verdict == Verdict::Slower);
    let slower: Vec<String> = slower.map(|page| page_name(&page.before.middle.request)).collect();
    if of(Verdict::Faster) > 0 || pair.all_pages().is_some_and(|all| all.verdict == Verdict::Faster) {
        match slower.as_slice() {
            [] => {}
            [first, second, third, _, ..] => {
                said.push_str(&format!(
                    ". Slower: {first}, {second}, {third} and {} more",
                    count(slower.len() - 3)
                ));
            }
            few => said.push_str(&format!(". Slower: {}", few.join(", "))),
        }
    }
    match of(Verdict::NotComparable) {
        0 => {}
        1 => said.push_str(". 1 page ended another way"),
        n => said.push_str(&format!(". {} pages ended another way", count(n))),
    }
    said + "."
}

/// `Fewer queries on 13 of 21 pages (259 fewer), more on 1 (1 more).` Only what all loads of a page agree on.
pub fn certain(pair: &SetPair) -> Vec<String> {
    let all = pair.pages.len();
    [Counted::Queries, Counted::Templates, Counted::Files]
        .into_iter()
        .filter_map(|what| {
            let changes = pair.pages.iter().flat_map(|page| &page.result.counts);
            let changes = changes.filter(|change| change.what == what);
            let (fewer, more): (Vec<_>, Vec<_>) = changes.partition(|change| change.after < change.before);
            let sum =
                |changes: &[&CountChange]| changes.iter().map(|one| one.before.abs_diff(one.after)).sum::<usize>();
            let side = |word: &str, changes: &[&CountChange], of: &str| {
                let pages = count(changes.len());
                (!changes.is_empty()).then(|| format!("{word} on {pages}{of} ({} {word})", count(sum(changes))))
            };
            let of = format!(" of {}", counted(all, "page", "pages"));
            let name = what.name(2);
            let first = |word: &str, changes: &[&CountChange]| {
                side(word, changes, &of).map(|text| text.replacen(word, &format!("{word} {name}"), 1))
            };
            let said = match first("fewer", &fewer) {
                Some(said) => match side("more", &more, "") {
                    Some(more) => format!("{said}, {more}"),
                    None => said,
                },
                None => first("more", &more)?,
            };
            let mut letters = said.chars();
            let start = letters.next()?.to_uppercase();
            Some(format!("{start}{}.", letters.as_str()))
        })
        .collect()
}

/// How far the verdict can be trusted.
pub fn note(pair: &SetPair) -> String {
    let rounds = |page: &Pair| page.rounds().map(|rounds| rounds.ratios.len());
    if let Some(rounds) = pair.pages.iter().map(rounds).min().flatten() {
        return if rounds < limits::ROUNDS {
            format!(
                "{} is too few to tell a real difference in time from noise: that takes {}.",
                counted(rounds, "round", "rounds"),
                limits::ROUNDS
            )
        } else {
            format!(
                "A page is faster or slower when its quickest load was that in every round. By chance that happens to 1 page in {}, so with many pages trust the typical page first.",
                1_u64 << (rounds - 1).min(62)
            )
        };
    }
    let loads = |page: &Pair| page.before.loads.len().min(page.after.loads.len());
    if pair.pages.iter().map(loads).min().unwrap_or(0) < 3 {
        return "Give at least 3 loads of each page on both sides to tell a real difference in time from noise."
            .to_owned();
    }
    let few = if pair.pages.iter().map(loads).min() == Some(3) {
        // 2 of the 20 ways to divide 6 loads over two sides have no overlap.
        " With 3 loads on each side, chance alone does that on 1 page in 10 as well. Take 5 or more."
    } else {
        ""
    };
    let note = if pair
        .pages
        .iter()
        .all(|page| in_turns(&page.before.loads, &page.after.loads))
    {
        "A page is faster or slower when the times of both sides don’t overlap."
    } else {
        "A page is faster or slower when the times of both sides don’t overlap. But most loads of one side came before those of the other, and then about 1 page in 10 seems faster or slower without any change: something else that the computer was doing. `flatline capture` loads both sides in turns."
    };
    format!("{note}{few}")
}

/// The sums of the loads in the middle, of the pages that ended the same way. `None` when a page doesn't have it.
pub fn figures(pair: &SetPair) -> Vec<(String, Unit, Option<f64>, Option<f64>)> {
    let comparable: Vec<&Pair> = pair.pages.iter().filter(|page| !page.result.other_outcome).collect();
    let Some(first) = comparable.first() else {
        return Vec::new();
    };
    let names = first
        .result
        .figures
        .iter()
        .map(|figure| (figure.name.clone(), figure.unit));
    names
        .map(|(name, unit)| {
            let of_all = |read: fn(&flatline_core::Figure) -> Option<f64>| -> Option<f64> {
                let figure = |page: &&Pair| {
                    page.result
                        .figures
                        .iter()
                        .find(|figure| figure.name == name)
                        .and_then(read)
                };
                comparable.iter().map(figure).sum()
            };
            let (before, after) = (of_all(|figure| figure.pinned), of_all(|figure| figure.current));
            (name.clone(), unit, before, after)
        })
        .collect()
}

/// When both sides failed the same way: such a page is quick, and says nothing about the page itself.
fn error_status(page: &Pair) -> Option<u16> {
    let [before, after] = [&page.before, &page.after].map(|side| side.middle.request.status);
    before.filter(|status| *status >= 400 && before == after)
}

fn write_comparison(out: &mut String, pair: &SetPair) -> std::fmt::Result {
    writeln!(out, "Before  {}\nAfter   {}\n", pair.before, pair.after)?;
    for line in certain(pair) {
        writeln!(out, "{line}")?;
    }
    writeln!(out, "{}\n{}", verdict(pair), note(pair))?;

    let figures = figures(pair);
    if !figures.is_empty() {
        let which = if pair.pages.iter().all(|page| page.rounds().is_some()) {
            "All pages together: the time of the quickest loads, and the rest of the load in the middle"
        } else {
            "All pages together, the load in the middle of each"
        };
        writeln!(out, "\n{which}")?;
    }
    for (name, unit, before, after) in &figures {
        let say = |value: &Option<f64>| match (value, unit) {
            (None, _) => "not measured".to_owned(),
            (Some(value), Unit::Ms) => time(*value),
            (Some(value), Unit::Count) => count(*value as usize),
            (Some(value), Unit::Bytes) => size(*value as u64),
        };
        let change = before.zip(*after).filter(|(before, _)| *before > 0.0);
        let change = change.map(|(before, after)| (after / before - 1.0) * 100.0);
        let change = change.filter(|change| change.abs() >= 0.5);
        writeln!(
            out,
            "  {name:<13} {:>12} → {}{}",
            say(before),
            say(after),
            change.map(|change| format!("  {change:+.0}%")).unwrap_or_default()
        )?;
    }

    writeln!(out, "\nPages")?;
    writeln!(
        out,
        "  {:>17}  {:<14}  {:>13}  {:>13}  Page",
        "Time", "Difference", "Queries", "Templates"
    )?;
    for page in &pair.pages {
        let (was, now) = (&page.before.middle.totals, &page.after.middle.totals);
        let result = &page.result;
        // Of loads in turns the times that the verdict is about.
        let times = page.rounds().map_or((was.duration_ms, now.duration_ms), |rounds| {
            (rounds.before_ms, rounds.after_ms)
        });
        let difference = match result.verdict {
            Verdict::Faster | Verdict::Slower => result.headline.as_str(),
            Verdict::NoDifference => "not clear",
            Verdict::NotComparable => "another way",
        };
        let two = |was: Option<usize>, now: Option<usize>| match was.zip(now) {
            None => "–".to_owned(),
            Some((was, now)) if was == now => count(now),
            Some((was, now)) => format!("{} → {}", count(was), count(now)),
        };
        let renders = |totals: &flatline_core::Totals| totals.templates.as_ref().map(|templates| templates.renders);
        writeln!(
            out,
            "  {:>17}  {difference:<14}  {:>13}  {:>13}  {}",
            format!("{} → {}", time(times.0), time(times.1)),
            two(Some(was.queries), Some(now.queries)),
            two(renders(was), renders(now)),
            page_name(&page.before.middle.request)
        )?;
        if let Some(status) = error_status(page) {
            writeln!(
                out,
                "  {:>17}  Answers with status {status} on both sides, so this is about its error page.",
                ""
            )?;
        }
        if result.other_outcome {
            writeln!(out, "  {:>17}  {}. {}", "", result.headline, result.summary)?;
        }
    }

    let changes = pair.changes();
    if !changes.is_empty() {
        writeln!(out, "\nFindings on all pages together")?;
    }
    for change in changes.iter().take(ROWS) {
        write_change(out, change)?;
    }
    write_more(out, changes.len())?;
    write_queries(out, &pair.queries())?;
    write_left_out(out, &pair.left_out)?;
    let sides = pair.pages.iter().flat_map(|page| [&page.before, &page.after]);
    write_loads_left_out(out, &loads_left_out(sides))?;
    writeln!(out, "\nAll about one page: the same command with --page <page>")
}

fn write_change(out: &mut String, change: &ChangeTotal) -> std::fmt::Result {
    let word = match change.what {
        What::Gone => "gone",
        What::Better => "better",
        What::New => "new",
        What::Worse => "worse",
        What::Same => "same",
    };
    let time_or_none = |ms: f64| if ms == 0.0 { "–".to_owned() } else { time(ms) };
    let [before, after] = match change.bytes {
        Some(bytes) => bytes.map(size),
        None => [change.before_ms, change.after_ms].map(time_or_none),
    };
    let runs = |n: usize| match n {
        0 => "–".to_owned(),
        n => format!("{}×", count(n)),
    };
    let place = match change.kind {
        Kind::ManyFileLookups | Kind::LargePage => &Place::Unknown,
        _ => &change.place,
    };
    writeln!(
        out,
        "  {word:<7} {before:>7} → {after:<7} {:>7} → {:<7} {:>9}  {}{}{}",
        runs(change.before_count),
        runs(change.after_count),
        counted(change.pages, "page", "pages"),
        change.kind.label(),
        if change.dev { " [dev]" } else { "" },
        about(&change.subject, place)
    )
}
