//! Copying, for Claude Code above all: what is copied from where, and saying that it worked.

use flatline_core::{Evidence, Finding, NOT_RECORDED, Place};
use rune::{CopyError, El, Tx};

use crate::controls::{Look, button, disabled, icons};
use crate::state::State;
use crate::tabs::Tab;
use crate::toast::Toast;
use crate::{compare, states, trace};

/// Puts it on the clipboard. `done` is what the window says once it is there: a browser can refuse.
pub(crate) fn copy(words: impl Into<String>, done: impl Into<String>, tx: &mut Tx) {
    let done = done.into();
    tx.copy_then(words, move |state: &mut State, result, tx| {
        tx.instant();
        let says = match result {
            Ok(()) => done,
            // The newer copy says so itself.
            Err(CopyError::Superseded) => return,
            Err(_) => "Copying didn’t work".to_owned(),
        };
        state.toast = Some(Toast::new(says, false, tx));
    });
}

/// The finding that the tab on screen is about, or why its prompt can't be copied. `None` when there is none.
fn finding(state: &State) -> Option<Result<&Finding, &'static str>> {
    match state.tab {
        Tab::Findings => state.finding().map(Ok),
        Tab::Trace => trace::finding(state).map(Ok),
        Tab::Compare => compare::chosen(state),
    }
}

/// `⇧C`: the finding as a prompt for Claude Code, from every tab.
pub(crate) fn prompt(state: &mut State, tx: &mut Tx) {
    match finding(state) {
        Some(Ok(finding)) => copy(finding.prompt.clone(), "Copied the prompt", tx),
        Some(Err(why)) => state.toast = Some(Toast::new(why, false, tx)),
        None => {}
    }
}

/// `C`: the SQL in the trace, the command when something is in the way, and otherwise the prompt.
pub(crate) fn key(state: &mut State, tx: &mut Tx) {
    if state.analysis().is_none() {
        states::copy_command(state, tx);
    } else if let Some(sql) = trace::sql(state).filter(|_| state.tab == Tab::Trace) {
        copy(sql, COPIED_SQL, tx);
    } else {
        prompt(state, tx);
    }
}

pub(crate) const COPIED_SQL: &str = "Copied the SQL";
pub(crate) const FOR_CLAUDE: &str = "Copy prompt for Claude Code";

/// Beside a finding.
pub(crate) fn main_button() -> El {
    let help = "Copy this finding as a prompt";
    button("copy", Some(&icons::COPY), FOR_CLAUDE, help, Look::Main, prompt).help_keys(["C"])
}

/// Beside the tabs, where the finding itself isn't on screen. `short`: only its icon.
pub(crate) fn small_button(state: &State, short: bool) -> Option<El> {
    let (key, label) = ("copy-prompt", if short { "" } else { "Copy prompt" });
    let keys: &[&str] = match state.tab {
        Tab::Findings => return None,
        Tab::Trace => &["Shift", "C"],
        Tab::Compare => &["C"],
    };
    Some(match finding(state)? {
        Ok(_) => {
            button(key, Some(&icons::COPY), label, FOR_CLAUDE, Look::Normal, prompt).help_keys(keys.iter().copied())
        }
        Err(why) => disabled(key, Some(&icons::COPY), label, why, Look::Normal),
    })
}

/// The statements of a finding.
pub(crate) fn sql_of(finding: &Finding) -> Option<String> {
    let statements: Vec<&str> = match &finding.evidence {
        Evidence::Queries(queries) => queries.statements.iter().map(|row| row.sql.as_str()).collect(),
        Evidence::Error(error) => error.sql.as_deref().into_iter().collect(),
        _ => Vec::new(),
    };
    let known: Vec<&str> = statements.into_iter().filter(|sql| *sql != NOT_RECORDED).collect();
    (!known.is_empty()).then(|| known.join("\n\n"))
}

/// The template or the file and line of a finding, if it is in one place, and whether that is a path.
pub(crate) fn place_of(finding: &Finding) -> Option<(&str, bool)> {
    match &finding.place {
        Place::Template { name, others: 0, .. } => Some((name, name.ends_with(".twig") || name.ends_with(".php"))),
        Place::Code { location } => Some((location, true)),
        _ => None,
    }
}
