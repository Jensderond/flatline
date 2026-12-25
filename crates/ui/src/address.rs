//! In a browser: the address says which project, request and tab are on screen, so that Back, a reload and a second tab
//! work. It holds nothing of the request itself: browsers keep addresses, and some send them elsewhere.

use flatline_core::texts;
use rune::Tx;

use crate::state::State;
use crate::tabs::{self, Tab};

/// The port of `flatline web`, unless another one is asked for.
pub const PORT: u16 = 4170;

/// So much of a trace ID tells the requests of a project apart. The end of it, because some tracers put zeros in front.
const SHORT_ID: usize = 7;

fn short(id: &str) -> &str {
    let from = id.len().saturating_sub(SHORT_ID);
    id.get(from..).unwrap_or(id)
}

/// Within this many seconds, choosing again is one step for Back: arrow keys can pass many requests.
const ONE_STEP: f64 = 1.0;

const TABS: [(Tab, &str); 3] = [
    (Tab::Findings, "findings"),
    (Tab::Trace, "trace"),
    (Tab::Compare, "compare"),
];

pub(crate) struct Address {
    /// The command that starts the server of this page again, on the same port.
    pub restart: &'static str,
    /// What the address bar says.
    shown: Place,
    title: String,
    /// Asked for by the address, and not there: its project doesn't run yet, or the request is gone.
    wanted: Option<Place>,
    /// When something was last chosen by hand.
    chosen: f64,
}

/// `/shop/4bf92f3/findings`
#[derive(Debug, Clone, PartialEq, Default)]
struct Place {
    project: Option<String>,
    /// The end of its trace ID, and the tab.
    request: Option<(String, Tab)>,
}

impl Place {
    fn of(state: &State) -> Self {
        let request = state.request.as_ref();
        Self {
            project: state.snapshot.open.clone(),
            request: request.map(|id| (short(id).to_owned(), state.tab)),
        }
    }

    fn read(url: &str) -> Self {
        let path = url.split_once("://").map_or(url, |(_, rest)| rest);
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let mut parts = path
            .split('/')
            .skip(1)
            .filter(|part| !part.is_empty())
            .map(str::to_owned);
        let project = parts.next();
        let request = parts.next().map(|id| {
            let name = parts.next().unwrap_or_default();
            let tab = TABS.iter().find(|(_, other)| *other == name);
            (id, tab.map_or(Tab::Findings, |(tab, _)| *tab))
        });
        Self { project, request }
    }

    /// DDEV only allows names that can be part of a host name, so nothing has to be escaped.
    fn path(&self) -> String {
        let mut path = format!("/{}", self.project.as_deref().unwrap_or_default());
        if let Some((id, tab)) = &self.request {
            let name = TABS.iter().find(|(other, _)| other == tab).map_or("", |(_, name)| name);
            path += &format!("/{id}/{name}");
        }
        path
    }
}

impl Address {
    pub fn new(url: &str) -> Self {
        let host = url.split("://").last().and_then(|rest| rest.split('/').next());
        let port = host.and_then(|host| host.split_once(':')?.1.parse::<u16>().ok());
        Self {
            restart: match port {
                // Once per page, so nothing piles up.
                Some(port) if port != PORT => format!("flatline web --no-open --port {port}").leak(),
                _ => "flatline web --no-open",
            },
            shown: Place::read(url),
            title: String::new(),
            wanted: None,
            chosen: f64::NEG_INFINITY,
        }
    }
}

/// Opens what the address of the page asks for, when the page starts.
pub(crate) fn start(state: &mut State) {
    let Some(address) = &mut state.address else { return };
    if let Some(project) = address.shown.project.clone() {
        address.wanted = Some(address.shown.clone());
        state.ask_for_project(&project);
    }
}

/// Back, Forward, or an address that was changed by hand.
pub(crate) fn go(state: &mut State, url: &str, tx: &mut Tx) {
    let Some(address) = &mut state.address else { return };
    tx.instant();
    // They were about what goes away now.
    state.menu = None;
    state.overview = false;
    let place = Place::read(url);
    address.shown = place.clone();
    address.wanted = None;
    match &place.project {
        Some(project) if state.snapshot.open.as_ref() != Some(project) => {
            address.wanted = Some(place.clone());
            state.open_project(project);
        }
        _ if show(state, &place, tx) => correct(state, tx),
        _ => wait_for(state, place, tx),
    }
}

/// Until what the address names is there, or something else is chosen, the address stays as it is.
fn wait_for(state: &mut State, place: Place, tx: &mut Tx) {
    if let Some(address) = &mut state.address {
        address.wanted = Some(place);
    }
    state.request = None;
    entitle(state, tx);
}

/// False when the request that it names isn't there.
fn show(state: &mut State, place: &Place, tx: &mut Tx) -> bool {
    let Some((id, tab)) = &place.request else { return true };
    let mut requests = state.snapshot.requests.iter().chain(&state.snapshot.pinned);
    let there = requests.find(|analysis| analysis.request.trace_id.ends_with(id));
    let Some(id) = there.map(|analysis| analysis.request.trace_id.clone()) else {
        return false;
    };
    state.select_request(&id, tx);
    tabs::open(state, *tab);
    true
}

/// The address names a request that isn't in the list of its project. The window says so, until another one is chosen.
pub(crate) fn is_lost(state: &State) -> bool {
    let wanted = state.address.as_ref().and_then(|address| address.wanted.as_ref());
    wanted.is_some_and(|wanted| wanted.request.is_some() && wanted.project == state.snapshot.open)
        && !state.snapshot.requests.is_empty()
        && state.request.is_none()
}

/// Instead of the one that is gone.
pub(crate) fn show_newest(state: &mut State, tx: &mut Tx) {
    let mut requests = state.snapshot.requests.iter();
    let page = requests.find(|analysis| analysis.request.takes_over(None));
    let newest = page.or(state.snapshot.requests.first());
    if let Some(id) = newest.map(|newest| newest.request.trace_id.clone()) {
        state.select_request(&id, tx);
        state.go_to_main();
    }
}

/// Before new data is taken in: what changed since the last time was chosen by hand, so Back leads to what was there.
pub(crate) fn chosen(state: &mut State, now: f64, tx: &mut Tx) {
    let mut place = Place::of(state);
    let Some(address) = &mut state.address else { return };
    // Another project was chosen before the one of the address was there.
    address
        .wanted
        .take_if(|wanted| place.project.is_some() && place.project != wanted.project);
    // Another request was chosen instead of the one that is gone. The view stays.
    if let Some(wanted) = address.wanted.take_if(|_| place.request.is_some())
        && let Some(((_, tab), (_, wanted))) = place.request.as_mut().zip(wanted.request)
    {
        *tab = wanted;
        state.tab = wanted;
    }
    if address.wanted.is_some() || address.shown == place {
        return;
    }
    let path = place.path();
    // Only refused for what is no address, and this is one.
    if now - address.chosen < ONE_STEP {
        tx.replace_url(&path).ok();
    } else {
        tx.push_url(&path).ok();
    }
    address.chosen = now;
    address.shown = place;
    entitle(state, tx);
}

/// After new data was taken in. What changed now isn't a step for Back.
pub(crate) fn arrived(state: &mut State, tx: &mut Tx) {
    let Some(address) = &mut state.address else { return };
    // Without a project, as when Docker is off, it may still come.
    let waits = state.follow.is_switching() || state.snapshot.open.is_none();
    if let Some(wanted) = address.wanted.take()
        && (waits || state.snapshot.open == wanted.project && !show(state, &wanted, tx))
    {
        return wait_for(state, wanted, tx);
    }
    correct(state, tx);
}

fn correct(state: &mut State, tx: &mut Tx) {
    let place = Place::of(state);
    if let Some(address) = &mut state.address
        && address.shown != place
    {
        tx.replace_url(&place.path()).ok();
        address.shown = place;
    }
    entitle(state, tx);
}

/// The title of the tab: `340 ms, shop`. Without the path, because browsers keep titles in their history on disk, and a path
/// can hold a token or the number of a customer.
fn entitle(state: &mut State, tx: &mut Tx) {
    let title = match (state.analysis(), &state.snapshot.open) {
        (Some(analysis), Some(project)) if !analysis.request.partial => {
            format!("{}, {project}", texts::time(analysis.totals.duration_ms))
        }
        _ => "Flatline".to_owned(),
    };
    if let Some(address) = &mut state.address
        && address.title != title
    {
        tx.set_title(title.clone());
        address.title = title;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_address_and_writes_the_same() {
        let place = |project: Option<&str>, request: Option<(&str, Tab)>| Place {
            project: project.map(str::to_owned),
            request: request.map(|(id, tab)| (id.to_owned(), tab)),
        };
        let cases = [
            ("/", place(None, None)),
            ("/shop", place(Some("shop"), None)),
            (
                "/my-shop.nl/4bf92f3/trace",
                place(Some("my-shop.nl"), Some(("4bf92f3", Tab::Trace))),
            ),
            (
                "/shop/4bf92f3/compare",
                place(Some("shop"), Some(("4bf92f3", Tab::Compare))),
            ),
        ];
        for (path, expected) in cases {
            assert_eq!(Place::read(&format!("http://127.0.0.1:4170{path}")), expected);
            assert_eq!(expected.path(), path);
        }
        // Typed by hand.
        for odd in ["/shop/4bf92f3", "/shop/4bf92f3/", "/shop//4bf92f3/nonsense?a=/b#c"] {
            let read = Place::read(&format!("http://localhost:4170{odd}"));
            assert_eq!(read, place(Some("shop"), Some(("4bf92f3", Tab::Findings))), "{odd}");
        }
    }

    #[test]
    fn knows_how_its_server_is_started_again() {
        for (url, command) in [
            ("http://127.0.0.1:4170/", "flatline web --no-open"),
            ("http://localhost:4170/shop/1/trace", "flatline web --no-open"),
            ("http://127.0.0.1:4171/shop", "flatline web --no-open --port 4171"),
        ] {
            assert_eq!(Address::new(url).restart, command);
        }
    }
}
