//! The menus: that of the projects, and that of the row under the pointer or the keyboard.

use flatline_core::same_page;
use rune::{Align, El, HasPopup, Icon, Key, Side, Tx, col, row, spacer, text};

use crate::controls::{Pressed, icons};
use crate::copy::{self, COPIED_SQL, FOR_CLAUDE, copy};
use crate::state::{Pane, State, beside};
use crate::tabs::{self, Tab};
use crate::theme::*;
use crate::{compare, trace};

/// The menu that is open.
pub(crate) struct Menu {
    of: Of,
    /// The name of the item that Enter chooses.
    pub marked: Option<String>,
    /// The names of the first projects, in the order of their numbers. They stay as they are while the list is open:
    /// a project that starts or stops doesn't give another one its number.
    numbers: Vec<String>,
    /// It is there because ⌘ is held, and goes away with it.
    shown_by_command: bool,
}

#[derive(PartialEq)]
enum Of {
    Projects,
    Row(At),
}

/// Where the menu of a row opens.
#[derive(Clone, PartialEq)]
pub(crate) enum At {
    Pointer(f32, f32),
    /// Below the element with this key.
    Below(String),
}

type Run = Box<dyn Fn(&mut State, &mut Tx)>;

struct Item {
    name: String,
    icon: &'static Icon,
    /// The key that does the same.
    key: &'static str,
    off: bool,
    run: Run,
}

fn item(name: impl Into<String>, icon: &'static Icon, run: impl Fn(&mut State, &mut Tx) + 'static) -> Item {
    Item {
        name: name.into(),
        icon,
        key: "",
        off: false,
        run: Box::new(run),
    }
}

impl Item {
    fn key(self, key: &'static str) -> Self {
        Self { key, ..self }
    }

    fn off(self, off: bool) -> Self {
        Self { off, ..self }
    }
}

// ---------------------------------------------------------------- opening and closing

impl State {
    /// While the menu of a row is open that row has to stay, and so does the line under a drag. New data waits.
    pub(crate) fn holds_still(&self) -> bool {
        self.part.drag.is_some() || self.has_row_menu()
    }

    fn has_row_menu(&self) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.of != Of::Projects)
    }

    pub(crate) fn toggle_projects(&mut self) {
        let first = self.snapshot.projects.first().map(|listed| &listed.project.name);
        let marked = self.snapshot.open.as_ref().or(first).cloned();
        self.menu = match self.menu {
            None if first.is_some() => Some(Menu {
                of: Of::Projects,
                marked,
                numbers: self.numbered(),
                shown_by_command: false,
            }),
            _ => None,
        };
    }

    /// While ⌘ is held. False when something else is open, or there is nothing to choose.
    pub(crate) fn show_projects(&mut self) -> bool {
        if self.menu.is_some() || self.overview || self.holds_still() || self.snapshot.projects.len() < 2 {
            return false;
        }
        self.toggle_projects();
        if let Some(menu) = &mut self.menu {
            menu.shown_by_command = true;
        }
        true
    }

    /// Not the one that was opened by hand. True when it was there.
    pub(crate) fn close_shown_projects(&mut self) -> bool {
        self.menu.take_if(|menu| menu.shown_by_command).is_some()
    }

    /// The projects that have a number, which starts at 1. Docker gives them by name, so the order is always the same.
    fn numbered(&self) -> Vec<String> {
        let projects = self.snapshot.projects.iter().take(9);
        projects.map(|listed| listed.project.name.clone()).collect()
    }

    /// Goes to the project with this number: the one that the list shows, if it is open. Without one nothing happens.
    pub(crate) fn open_project_at(&mut self, number: usize) {
        let shown = self.menu.as_ref().filter(|menu| menu.of == Of::Projects);
        let names = shown.map_or_else(|| self.numbered(), |menu| menu.numbers.clone());
        let mut running = self.snapshot.projects.iter().map(|listed| &listed.project.name);
        if let Some(name) = names
            .get(number - 1)
            .filter(|name| running.any(|running| running == *name))
        {
            self.open_project(name);
        }
    }

    /// Of the selected row.
    pub(crate) fn open_row_menu(&mut self, at: At) {
        self.menu = Some(Menu {
            of: Of::Row(at),
            marked: None,
            numbers: Vec::new(),
            shown_by_command: false,
        });
        // The first one that works now.
        let first = self.menu_names().into_iter().next();
        self.menu = self
            .menu
            .take()
            .filter(|_| first.is_some())
            .map(|menu| Menu { marked: first, ..menu });
    }

    /// The menu key, for the row that the arrow keys are at.
    pub(crate) fn open_menu_below_row(&mut self) {
        // A menu that has no row to stand below would take the keys without being seen. The row of a closed group isn't
        // about the request in it.
        let is_hidden = self.pane == Pane::Requests && self.request_row() != self.request;
        if let Some(row) = self.selected_row().filter(|_| !is_hidden) {
            self.open_row_menu(At::Below(row));
        }
    }

    /// The names of the items that can be chosen.
    fn menu_names(&self) -> Vec<String> {
        match self.menu.as_ref().map(|menu| &menu.of) {
            None => Vec::new(),
            Some(Of::Projects) => {
                let projects = self.snapshot.projects.iter();
                projects.map(|listed| listed.project.name.clone()).collect()
            }
            Some(Of::Row(_)) => {
                let items = items(self).into_iter();
                items.filter(|item| !item.off).map(|item| item.name).collect()
            }
        }
    }

    pub(crate) fn key_in_menu(&mut self, key: &Key, letter: Option<&str>, tx: &mut Tx) -> bool {
        let names = self.menu_names();
        let Some(menu) = &mut self.menu else { return false };
        let by = match key {
            Key::Down => 1,
            Key::Up => -1,
            Key::Home => isize::MIN,
            Key::End => isize::MAX,
            // The key that opened the menu can still be held.
            Key::Enter | Key::Text(_) if tx.key_repeat() => return true,
            Key::Enter => {
                self.choose(tx);
                return true;
            }
            Key::Text(text) if text == " " => {
                self.choose(tx);
                return true;
            }
            Key::Escape | Key::Backspace => {
                self.menu = None;
                return true;
            }
            Key::Text(_) if letter == Some("s") && menu.of == Of::Projects => {
                self.menu = None;
                return true;
            }
            // Also without ⌘, which a browser keeps to itself.
            Key::Text(_) if menu.of == Of::Projects => {
                let number = letter
                    .and_then(|letter| letter.parse().ok())
                    .filter(|number| *number > 0);
                if let Some(number) = number {
                    self.open_project_at(number);
                }
                return number.is_some();
            }
            _ => return false,
        };
        menu.marked = beside(&names, menu.marked.as_ref(), by).map(|(name, _)| name);
        true
    }

    /// Does what the marked item says.
    fn choose(&mut self, tx: &mut Tx) {
        let Some(marked) = self.menu.as_ref().and_then(|menu| menu.marked.clone()) else {
            return;
        };
        if self.has_row_menu() {
            let chosen = items(self).into_iter().find(|item| item.name == marked && !item.off);
            self.menu = None;
            if let Some(chosen) = chosen {
                (chosen.run)(self, tx);
            }
        } else {
            self.open_project(&marked);
        }
    }
}

/// On a row: selects it, and shows what can be done with it.
pub(crate) fn on_row(row: El, select: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row.has_popup(HasPopup::Menu)
        .on_secondary_press(move |state: &mut State, at, tx: &mut Tx| {
            tx.instant();
            select(state, tx);
            state.open_row_menu(At::Pointer(at.x, at.y));
        })
}

// ---------------------------------------------------------------- what can be done with a row

/// For the selected row of the list that the arrow keys are for.
fn items(state: &State) -> Vec<Item> {
    match (state.pane, state.tab) {
        (Pane::Requests, _) => for_request(state),
        (Pane::Main, Tab::Findings) => for_finding(state),
        (Pane::Main, Tab::Trace) => for_trace(state),
        (Pane::Main, Tab::Compare) => for_change(state),
    }
}

fn jaeger(state: &State) -> Item {
    item("Open in Jaeger", &icons::OUT, trace::open_in_jaeger)
        .key("O")
        .off(!trace::has_jaeger(state))
}

fn for_request(state: &State) -> Vec<Item> {
    let Some(now) = state.analysis() else { return Vec::new() };
    let pinned = state.snapshot.pinned.as_ref();
    // As it is on screen: with its query, without secrets.
    let (id, path) = (&now.request.trace_id, now.request.address());
    let is_pinned = pinned.is_some_and(|pinned| pinned.request.trace_id == *id);
    let pin = match pinned {
        _ if is_pinned => "Unpin this request",
        Some(_) => "Pin this instead",
        None => "Pin this request",
    };
    let mut items = vec![
        item(pin, &icons::PIN, compare::pin)
            .key("P")
            .off(!compare::is_whole(now) && !is_pinned),
    ];
    if !is_pinned && pinned.is_some_and(|pinned| same_page(&now.request, &pinned.request)) {
        let compare = item("Compare with the pinned one", &icons::TRACE, |state, _| {
            tabs::open(state, Tab::Compare);
        });
        items.push(compare.key("D"));
    }
    items.push(jaeger(state));
    if !path.is_empty() {
        items.push(item("Copy path", &icons::COPY, move |_, tx| {
            copy(path.clone(), "Copied the path", tx);
        }));
    }
    items
}

fn for_finding(state: &State) -> Vec<Item> {
    let Some(finding) = state.finding() else {
        return Vec::new();
    };
    let mut items = vec![
        item(FOR_CLAUDE, &icons::COPY, copy::prompt).key("C"),
        item("Show in trace", &icons::TRACE, |state, _| trace::open(state)).key("Enter"),
    ];
    if let Some(sql) = copy::sql_of(finding) {
        items.push(item("Copy SQL", &icons::COPY, move |_, tx| {
            copy(sql.clone(), COPIED_SQL, tx)
        }));
    }
    if let Some((place, is_path)) = copy::place_of(finding) {
        let (place, name) = (place.to_owned(), if is_path { "Copy path" } else { "Copy name" });
        items.push(item(name, &icons::COPY, move |_, tx| {
            copy(place.clone(), format!("Copied {place}"), tx);
        }));
    }
    items
}

fn for_trace(state: &State) -> Vec<Item> {
    let mut items = Vec::new();
    if let Some(open) = trace::is_unfolded(state) {
        let (name, icon) = if open {
            ("Fold", &icons::DOWN)
        } else {
            ("Unfold", &icons::RIGHT)
        };
        items.push(item(name, icon, |state, _| trace::toggle(state)).key("Enter"));
    }
    if let Some(sql) = trace::sql(state) {
        let copy = item("Copy SQL", &icons::COPY, move |_, tx| copy(sql.clone(), COPIED_SQL, tx));
        items.push(copy.key("C"));
    }
    if trace::finding(state).is_some() {
        items.push(item(FOR_CLAUDE, &icons::COPY, copy::prompt).key("Shift C"));
    }
    items.push(jaeger(state));
    items
}

fn for_change(state: &State) -> Vec<Item> {
    let Some(chosen) = compare::chosen(state) else {
        return Vec::new();
    };
    vec![
        item(FOR_CLAUDE, &icons::COPY, copy::prompt)
            .key("C")
            .off(chosen.is_err()),
        item("Show the finding", &icons::RIGHT, compare::open_row).key("Enter"),
    ]
}

// ---------------------------------------------------------------- on screen

/// The menu of a row, over everything else.
pub(crate) fn view(state: &State) -> Option<El> {
    let menu = state.menu.as_ref()?;
    let Of::Row(at) = &menu.of else { return None };
    let shown = items(state).into_iter().map(|item| {
        let on = menu.marked.as_ref() == Some(&item.name);
        let ink = color(if item.off { DISABLED } else { INK });
        let soft = color(match (item.off, on) {
            (true, _) => DISABLED,
            (_, true) => SOFT_ON,
            _ => SOFT,
        });
        menu.entry(&item.name, item.off)
            .child(rune::icon(item.icon, 14.0).color(ink))
            .child(text(item.name.clone()).font(BODY).color(ink))
            .child(spacer())
            .child(text(item.key).font(BODY).color(soft).pl(16.0).a11y_hidden())
    });
    let list = list("What to do with this row", menu, shown.collect()).min_w(230.0);
    Some(match at {
        At::Pointer(x, y) => list.anchored_rect_fit([*x, *y, 0.0, 0.0], Side::Bottom, Align::Start, 0.0),
        At::Below(row) => list.anchored_fit(row.clone(), Side::Bottom, Align::Start, -4.0),
    })
}

/// What all menus have in common.
pub(crate) fn list(label: &'static str, menu: &Menu, items: Vec<El>) -> El {
    col()
        .key("menu")
        .role("menu")
        .label(label)
        .focusable(true)
        .no_focus_ring()
        .active_descendant(
            menu.marked
                .as_ref()
                .map(|name| menu.entry_key(name))
                .unwrap_or_default(),
        )
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            tx.instant();
            state.menu = None;
        })
        .anchored_margin(6.0)
        .padding(6.0)
        .radius(9.0)
        .fill(color(CONTROL))
        .border(1.0, color(EDGE))
        .children(items)
}

impl Menu {
    pub fn number_of(&self, project: &str) -> Option<usize> {
        let place = self.numbers.iter().position(|name| name == project);
        place.map(|place| place + 1)
    }

    fn entry_key(&self, name: &str) -> String {
        match self.of {
            Of::Projects => format!("project-{name}"),
            Of::Row(_) => format!("item-{name}"),
        }
    }

    /// One line of it.
    pub fn entry(&self, name: &str, off: bool) -> El {
        let entry = row()
            .key(self.entry_key(name))
            .role("menuitem")
            .h(34.0)
            .px(9.0)
            .gap(10.0)
            .items_center()
            .radius(5.0);
        if off {
            return entry.disabled(true);
        }
        let (hovered, pressed) = (name.to_owned(), name.to_owned());
        let mark = |state: &mut State, name: &str| {
            if let Some(menu) = &mut state.menu {
                menu.marked = Some(name.to_owned());
            }
        };
        let entry = entry
            .on_hover(move |state: &mut State| mark(state, &hovered))
            .pressed(EDGE_ON)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                tx.instant();
                mark(state, &pressed);
                state.choose(tx);
            });
        if self.marked.as_deref() == Some(name) {
            entry.fill(color(SELECTED))
        } else {
            entry
        }
    }
}
