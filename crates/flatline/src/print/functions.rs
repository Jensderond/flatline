//! Which PHP functions take the time, as text.

use std::fmt::Write as _;

use flatline_core::texts::{count, counted, percent, time};
use flatline_core::{Function, Functions, limits};

use crate::functions::notes;

const ROWS: usize = 25;
const OWN: usize = 8;

pub fn text(page: &str, found: &Functions, turn_off: &str) -> String {
    let mut out = String::new();
    // Writing to a String can't fail.
    let _ = write_text(&mut out, page, found, turn_off);
    out.trim_end().to_owned()
}

fn write_text(out: &mut String, page: &str, found: &Functions, turn_off: &str) -> std::fmt::Result {
    writeln!(
        out,
        "{page}\n{}{}, {} each on average. {}, one about every {:.0} ms.",
        counted(found.loads, "load", "loads"),
        if found.pages > 1 {
            format!(" of {} pages", count(found.pages))
        } else {
            String::new()
        },
        time(found.duration_ms),
        counted(found.samples, "sample", "samples"),
        found.interval_ms
    )?;
    for note in notes(found) {
        writeln!(out, "{note}")?;
    }
    if found.functions.is_empty() {
        writeln!(out, "\nNo function takes enough time to stand out.")?;
    } else {
        writeln!(
            out,
            "\nPHP functions with all that they call, in one load{}. An estimate: ± is how far off it easily is",
            if found.pages > 1 {
                ", and on how many pages they were seen"
            } else {
                ""
            }
        )?;
    }
    let near = found
        .functions
        .iter()
        .filter(|one| one.depth <= limits::FUNCTION_LEVELS);
    let shown: Vec<&Function> = near.take(ROWS).collect();
    for function in &shown {
        write_function(out, function, found.pages)?;
    }
    if found.functions.len() > shown.len() {
        writeln!(
            out,
            "  … {} more, all of them with --json",
            count(found.functions.len() - shown.len())
        )?;
    }
    if !found.own.is_empty() {
        writeln!(out, "\nWhat PHP itself was busy with, without what that calls")?;
    }
    for own in found.own.iter().take(OWN) {
        writeln!(out, "  {:>7}  {}", time(own.ms), own.name)?;
    }
    if found.waiting_ms > 0.0 {
        writeln!(
            out,
            "\nWaiting for the database and other servers, about {}, isn’t in these figures.",
            time(found.waiting_ms)
        )?;
    }
    writeln!(
        out,
        "\nSampling makes a page slower. Turn it off before you measure times:\n  {turn_off}"
    )
}

fn write_function(out: &mut String, function: &Function, pages: usize) -> std::fmt::Result {
    let through = function.through.as_ref().map(|name| format!(" → {name}"));
    // The one above it says it already.
    let template = function.template.as_ref().filter(|_| function.depth == 0);
    let template = template.map(|name| format!("  (mostly in {name})"));
    let seen_on = match pages {
        0 | 1 => String::new(),
        _ => format!("{:>9}  ", format!("{} of {pages}", function.pages)),
    };
    writeln!(
        out,
        "  {:>7} {:<5} {:>4}  {seen_on}{}{}{}{}",
        time(function.ms),
        format!("±{:.0}", function.margin_ms.max(1.0)),
        percent(function.share),
        "    ".repeat(function.depth),
        function.name,
        through.unwrap_or_default(),
        template.unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use flatline_core::OwnTime;

    use super::*;

    fn function(name: &str, depth: usize, ms: f64) -> Function {
        Function {
            name: name.to_owned(),
            through: None,
            depth,
            ms,
            margin_ms: 6.8,
            share: ms / 210.0,
            samples: 130,
            pages: 1,
            template: Some("_parts/form".to_owned()),
        }
    }

    #[test]
    fn says_what_takes_the_time_and_how_sure_it_is() {
        let form = Function {
            through: Some("a\\Rendering::renderPage".to_owned()),
            ..function("a\\Rendering::renderForm", 0, 78.0)
        };
        let mut found = Functions {
            loads: 20,
            pages: 1,
            lost: 0,
            duration_ms: 210.0,
            samples: 328,
            interval_ms: 10.1,
            waiting_ms: 24.0,
            functions: vec![form, function("a\\Html::merge", 1, 18.0)],
            own: vec![OwnTime {
                name: "finfo_file".to_owned(),
                ms: 27.0,
                samples: 46,
            }],
        };
        let said = text("shop.test/news", &found, "turn it off");
        for part in [
            "shop.test/news\n20 loads, 210 ms each on average. 328 samples, one about every 10 ms.\n\n",
            "\n    78 ms ±7     37%  a\\Rendering::renderForm → a\\Rendering::renderPage  (mostly in _parts/form)\n",
            "\n    18 ms ±7      9%      a\\Html::merge\n",
            "\n    27 ms  finfo_file\n",
            "about 24 ms",
            "\n  turn it off",
        ] {
            assert!(said.contains(part), "{part:?} isn’t in\n{said}");
        }
        assert_eq!(notes(&found), [""; 0]);

        (found.pages, found.functions[1].pages) = (14, 12);
        let said = text("All pages", &found, "turn it off");
        for part in [
            "All pages\n20 loads of 14 pages, 210 ms each",
            "9%   12 of 14      a\\Html::merge\n",
            "about as often",
        ] {
            assert!(said.contains(part), "{part:?} isn’t in\n{said}");
        }
        found.pages = 1;

        (found.loads, found.lost, found.interval_ms) = (5, 3, 5.0);
        let notes = notes(&found).join("\n");
        for part in ["3 of the 8 loads", "5 ms apart", "With 5 loads"] {
            assert!(notes.contains(part), "{part:?} isn’t in\n{notes}");
        }
    }
}
