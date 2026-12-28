//! Shorter names for where there is little room.

use flatline_core::{Analysis, Finding, Kind, Layer, Media, Place, Request, Work, limits};
use rune::LocalTime;

/// The name of a template or file without its folders, unless the name says too little by itself.
pub fn short(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((_, name)) if !name.starts_with('_') && !name.starts_with("index.") => name,
        _ => path,
    }
}

/// Also without the word that all Blade components start with.
pub fn shorter(path: &str) -> &str {
    short(path.strip_prefix("components.").unwrap_or(path))
}

/// `in card.twig`, `mostly in card.twig`, `outside templates`.
pub fn place(place: &Place) -> String {
    match place {
        Place::Template { name, others, mostly } => {
            let mostly = if *mostly { "mostly " } else { "" };
            let others = match others {
                0 => String::new(),
                others => format!(" and {others} more"),
            };
            format!("{mostly}in {}{others}", short(name))
        }
        other => other.to_string(),
    }
}

/// The second line of a finding in the list: what it is about and where.
pub fn about(finding: &Finding) -> String {
    let place_is_code = matches!(finding.place, Place::Template { .. });
    // The message of an error stands beside its name.
    let subject = if finding.kind == Kind::Error {
        ""
    } else {
        &finding.subject
    };
    match (subject, &finding.place) {
        (_, Place::Code { location }) => short(location).to_owned(),
        ("", Place::Template { mostly: false, .. }) => place(&finding.place)["in ".len()..].to_owned(),
        ("", other) => place(other),
        // That is said once, beside the tabs.
        (subject, Place::Unknown) => subject.to_owned(),
        (subject, other) if place_is_code => format!("{subject} {}", place(other)),
        (subject, other) => format!("{subject}, {}", place(other)),
    }
}

/// What a row of the trace did. Beside its icon a query starts with its tables, and says what it does with them only
/// when that isn't just reading rows: `users, posts`, `count of posts`, `insert queue`.
pub fn work(work: &Work) -> String {
    let label = work.label.as_str();
    let (first, rest) = label.split_once(' ').unwrap_or((label, ""));
    let is_verb = first.bytes().all(|letter| letter.is_ascii_uppercase());
    match work.layer {
        // Blade puts the package before it: `laravel-exceptions-renderer::components.card`.
        Layer::Templates => match label.split_once("::") {
            Some((_, name)) if !name.is_empty() => shorter(name).to_owned(),
            _ => short(label).to_owned(),
        },
        Layer::Http => label.replacen("https://", "", 1).replacen("http://", "", 1),
        Layer::Database if is_verb && !rest.is_empty() => {
            let total = rest.split_once(' ');
            let total = total.filter(|(name, _)| ["COUNT", "SUM", "MIN", "MAX", "AVG"].contains(name));
            match (first, total) {
                ("SELECT", Some((name, tables))) => format!("{} of {tables}", name.to_lowercase()),
                ("SELECT", None) => rest.to_owned(),
                _ => format!("{} {rest}", first.to_lowercase()),
            }
        }
        _ => label.to_owned(),
    }
}

/// A path that doesn't fit loses its middle: the start and the end tell pages apart.
pub fn middle(path: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(path) {
        return path.to_owned();
    }
    let letters: Vec<char> = path.chars().collect();
    let cut = |kept: usize| {
        let end = (kept * 3).div_ceil(5);
        let start = letters[..kept - end].iter();
        start
            .chain(&['…'])
            .chain(&letters[letters.len() - end..])
            .collect::<String>()
    };
    // The most that fits, but always enough to recognise something.
    let (mut fitting, mut too_many) = (6.min(letters.len()), letters.len());
    while fitting + 1 < too_many {
        let half = usize::midpoint(fitting, too_many);
        if fits(&cut(half)) {
            fitting = half;
        } else {
            too_many = half;
        }
    }
    cut(fitting)
}

/// What to call a request: its address comes with its last span.
pub fn page(request: &Request) -> String {
    match request.path.as_str() {
        "" if request.partial => "unknown page".to_owned(),
        "" => "without a path".to_owned(),
        _ => request.address(),
    }
}

/// The same with its host.
pub fn whole_page(request: &Request) -> String {
    if request.path.is_empty() {
        page(request)
    } else {
        request.full_address()
    }
}

/// What tells an image or file from the others of its page: `model-ship.jpg`, `transformId=104`.
pub fn media(request: &Request) -> &str {
    let name = request.path.rsplit('/').next().unwrap_or_default();
    match (request.media(), &request.query) {
        (Some(Media::Transform), Some(query)) if !query.is_empty() => query,
        _ => name,
    }
}

/// `14:05`, or `25 Dec, 14:05` when that was another day.
pub fn moment(at: LocalTime, now: LocalTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let clock = format!("{:02}:{:02}", at.hour, at.minute);
    let day = |time: LocalTime| (time.year, time.month, time.day);
    if day(at) == day(now) {
        clock
    } else {
        format!("{} {}, {clock}", at.day, MONTHS[at.month as usize - 1])
    }
}

/// A request of which nothing came in for this long probably never gets complete.
const BROKE_OFF_MS: i64 = 60_000;

/// Whether the rest of a partial request can still be expected.
pub fn is_coming_in(analysis: &Analysis, now_ms: i64) -> bool {
    let last = analysis.request.started_at_ms as i64 + analysis.totals.duration_ms as i64;
    // Of one that is too large it isn't known sooner that it still grows.
    let counted = analysis.too_large.map_or(0, |_| limits::COUNTED.as_millis() as i64);
    analysis.request.partial && now_ms - last < BROKE_OFF_MS + counted
}

/// `just now`, `10s ago`, and when that will read differently, in milliseconds since 1970. In steps of ten seconds:
/// drawing the window every second, for every row in turn, costs a browser too much.
pub fn age(started_ms: u64, now_ms: i64) -> (String, i64) {
    let started = started_ms as i64;
    let seconds = (now_ms - started).max(0) / 1000;
    let (text, next) = match seconds {
        0..10 => ("just now".to_owned(), 10),
        10..60 => (format!("{}s ago", seconds / 10 * 10), (seconds / 10 + 1) * 10),
        60..3600 => (format!("{}m ago", seconds / 60), (seconds / 60 + 1) * 60),
        3600..86_400 => (format!("{}h ago", seconds / 3600), (seconds / 3600 + 1) * 3600),
        _ => (format!("{}d ago", seconds / 86_400), (seconds / 86_400 + 1) * 86_400),
    };
    (text, started + next * 1000)
}

/// The same where there is little room: `now`, `10s`.
pub fn short_age(age: &str) -> String {
    age.trim_end_matches(" ago").trim_start_matches("just ").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_names_that_still_say_enough() {
        assert_eq!(short("_components/exhibition-card.twig"), "exhibition-card.twig");
        assert_eq!(short("exhibitions/_index.twig"), "exhibitions/_index.twig");
        assert_eq!(short("shop/index.twig"), "shop/index.twig");
        assert_eq!(shorter("components.product-card"), "product-card");
    }

    #[test]
    fn names_what_a_row_did() {
        let named = |layer: Layer, label: &str| {
            work(&Work {
                id: 0,
                label: label.into(),
                layer,
                detail: String::new(),
                schema: false,
            })
        };
        for (label, name) in [
            ("SELECT users, posts +2", "users, posts +2"),
            ("SELECT COUNT posts", "count of posts"),
            ("INSERT queue", "insert queue"),
            ("SELECT", "SELECT"),
            ("PDO::connect", "PDO::connect"),
            ("query not recorded", "query not recorded"),
        ] {
            assert_eq!(named(Layer::Database, label), name);
        }
        assert_eq!(named(Layer::Http, "GET https://a.test/b"), "GET a.test/b");
        assert_eq!(named(Layer::Templates, "_parts/card.twig"), "card.twig");
        let package = "laravel-exceptions-renderer::components.frame-code";
        assert_eq!(named(Layer::Templates, package), "frame-code");
        assert_eq!(named(Layer::Templates, "components.mega-menu"), "components.mega-menu");
        assert_eq!(named(Layer::Php, "SELECT something"), "SELECT something");
    }

    #[test]
    fn cuts_the_middle_of_a_path() {
        let middle = |path: &str, room: usize| middle(path, |path| path.chars().count() <= room);
        assert_eq!(middle("/about", 10), "/about");
        assert_eq!(middle("/exhibitions/salt-and-steam", 22), "/exhibit…alt-and-steam");
        assert_eq!(
            middle("/één/twee-drie-vier", 10),
            "/éé…-vier".replace("-vier", "e-vier")
        );
        assert_eq!(middle("/about/us", 1), "/a…t/us");
    }

    #[test]
    fn says_how_old_and_when_that_changes() {
        let at = |seconds: i64| age(1_000_000, 1_000_000 + seconds * 1000);
        assert_eq!(at(-3), ("just now".into(), 1_010_000));
        assert_eq!(at(9), ("just now".into(), 1_010_000));
        assert_eq!(at(12), ("10s ago".into(), 1_020_000));
        assert_eq!(at(59), ("50s ago".into(), 1_060_000));
        assert_eq!(at(125), ("2m ago".into(), 1_180_000));
        assert_eq!(at(7300), ("2h ago".into(), 1_000_000 + 10_800_000));
        assert_eq!(at(86_399), ("23h ago".into(), 1_000_000 + 86_400_000));
        assert_eq!(at(200_000), ("2d ago".into(), 1_000_000 + 259_200_000));
    }

    #[test]
    fn says_the_day_when_it_was_another_one() {
        // 26 December 2026, 00:30 in Amsterdam.
        let now = 1_798_241_400_000;
        let said = |minutes_ago: i64| {
            let local = |ms| LocalTime::at_offset(ms, 3600);
            moment(local(now - minutes_ago * 60_000), local(now))
        };
        assert_eq!([said(0), said(30)], ["00:30", "00:00"]);
        assert_eq!([said(31), said(24 * 60)], ["25 Dec, 23:59", "25 Dec, 00:30"]);
    }
}
