//! What `--help` says, for all commands together and for each of them.

pub const ALL: &str = "\
Shows what made a page of a local DDEV site slow.

Usage:
  flatline                                     open the window
  flatline web [--port <port>] [--no-open]     show the same in your browser

One page:
  flatline requests <project> [page]           list the last requests, with their trace IDs
  flatline inspect <project> [request]         print the findings of one request
  flatline compare <project> <before> [after]  print what got better or worse
  flatline functions <project> [page]          list the PHP functions that take the time

All pages at once:
  flatline summary <project>                   add up the findings of all pages
  flatline save <project> <name> [page …]      keep the last loads of the pages under a name
  flatline compare <project> <name>            compare them with the newest loads of those pages
  flatline sets <project>                      list what was saved, or remove it
  flatline capture <project> <name> …          load two versions of the code in turns, and compare

  flatline skill [--install]                   print how a coding agent can use Flatline
  flatline <command> --help                    the options of a command, with examples
  flatline --version

A page is /path, host/path or a whole address. Quote it for the shell when it has a ? or &.";

const WEB: &str = "\
Shows Flatline in your browser instead of its own window.

  flatline web [--port <port>] [--no-open]

Only this Mac can reach it, at http://127.0.0.1:4170 or the port you choose.

  --port 5000   another port, from 1024 on
  --no-open     start it without opening the browser";

const REQUESTS: &str = "\
Lists the last requests of a project, newest first, with their trace IDs.

  flatline requests <project> [page]

With a page only the loads of that page, and the time in the middle.

  --last 5   at most the last 5
  --ids      only their trace IDs, as compare and save take them. Of a page without a ? only the
             loads without one
  --json     for scripts

  flatline requests my-site /news --last 5 --ids

A page is /path, host/path or a whole address. Quote it for the shell when it has a ? or &.";

const INSPECT: &str = "\
Prints the findings of one request, the most expensive first, and its timeline.

  flatline inspect <project> [request]

The request is a trace ID or a page, of which it takes the newest load. Without one: the last page
that anyone loaded.

  --findings   leave out the timeline
  --prompt 1   print only the prompt for finding 1, ready for Claude Code
  --json       everything Flatline knows. With --findings a much shorter version

  flatline inspect my-site /news --findings

A page is /path, host/path or a whole address. Quote it for the shell when it has a ? or &.";

const COMPARE: &str = "\
Prints what got better or worse, of one page or of all pages of a saved set.

  flatline compare <project> <before> [after]

Before and after are each one of these:
  id           a trace ID, as flatline requests lists them
  id,id,id     several loads of one page: it compares those in the middle
  name         a set that you saved with flatline save. Every page is compared with the same page
               of the other side, and the findings are added up
  pinned       only before: the request that is pinned in the window

Without after: the newest load of that page. For a set the newest loads of each of its pages since
then, as many as were saved. So load each page once more than that: the first load after a change
also fills caches.

  --page /news   of a set only this page, in full
  --json         for scripts

  flatline compare my-site 4bf92f35,00f067aa,0ba902b7 a3ce929d,0e0e4736,53995c3f
  flatline compare my-site before
  flatline compare my-site before after --page /news

With 3 loads or more on each side it says faster or slower only when the times of both sides don’t
overlap. Fewer queries, templates or file lookups are said when all loads agree on it.

When all loads of one side came first, something else that the computer was doing can make a page
seem faster or slower too: without any change that happened to 1 page in 10. flatline capture loads
both sides in turns.";

const CAPTURE: &str = "\
Loads pages with two versions of your code in turns, and compares them. Use it for a small gain: what
else the computer does then slows down both sides.

  flatline capture <project> <name> --before <command> --after <command> [page …]

The commands switch the site to each version, and run in the folder of the project, wherever you are.
A round is one turn of both: before after, after before, and so on. At the end the site is on the
version after. Without pages it takes every page that Jaeger has. They have to be on this computer.

Each command runs many times, so both have to work from either version, also twice in a row. Switch
between branches with everything committed: git switch takes uncommitted changes along to the other
version. git stash is refused, because it could take another stash of yours.

  --urls pages.txt       a file with one page on each line
  --unchanged /contact   a page that the change doesn’t touch, to see whether it stays the same
  --check <command>      runs after each switch. If it prints the same twice, nothing switched
  --header 'Cookie: …'   for pages behind a login. It stays in the history of your shell. @file reads
                         headers from a file instead, one on each line
  --before-each <cmd>    runs before each load, to clear a cache. $FLATLINE_URL is the page
  --rounds 6             fewer agree by chance too often, so then it doesn’t say faster or slower
  --loads 3              in each round, of each page. The quickest one counts
  --warm 3               after each switch, load each page so many times first
  --wait 3               seconds to wait after each switch
  --replace              replace what was saved under this name
  --json                 for scripts

  flatline capture my-site menu --before 'git switch main' --after 'git switch menu' / /news

Look first at what it says about the typical page: with 14 pages, one of them easily seems different
by chance. A difference near the limit of 1% can be a third smaller than it says.

If a switch starts work in the background, such as a queue, let the command wait until that is done.
Both sides are saved, as menu-before and menu-after. After Ctrl-C it finishes the command that runs,
switches to the version after, and keeps the complete rounds as menu-partial-before and -after.";

const FUNCTIONS: &str = "\
Lists the PHP functions that take the most time of a page. That is time which no query, template or
file lookup explains, such as what a plugin does.

  flatline functions <project> [page | id,id,…]

Without a page it adds up all pages that Jaeger has, and says on how many of them each function was
seen. That finds what is small on one page and happens on all. Load every page about as often.

It comes from samples: every 10 ms the add-on writes down what PHP is doing. One load has few of
them, so this adds up the last 20 loads of the page. It is an estimate. A request has no samples in
its first 30 ms or so: that time is divided over the functions, which matters for a quick page.

Turn it on in the folder of the project, load the page 20 times, and turn it off again, because it
makes pages slower:

  ddev apm functions on
  ddev apm functions off

With an add-on from before version 1.2.0 it needs these, and a ddev restart after each:

  ddev dotenv set .ddev/.env.web.otel-apm --otel-php-inferred-spans-enabled=true \\
    --otel-php-inferred-spans-sampling-interval=10ms
  ddev dotenv set .ddev/.env.web.otel-apm --otel-php-inferred-spans-enabled=false

  --last 40   the last 40 loads. More loads make small functions more certain
  --json      for scripts

  flatline functions my-site /news
  flatline functions my-site";

const SUMMARY: &str = "\
Adds up the findings of all pages that Jaeger has, so that you see what costs the site the most.

  flatline summary <project>

Each page counts once, with the load in the middle of its last 5. Only pages that answered with
status 2xx count.

  --last 3   of each page the last 3 loads. With 1 only the newest, for example right after a change
  --json     for scripts, with all findings and where each costs the most";

const SAVE: &str = "\
Keeps the last loads of the pages of a project under a name, to compare later ones with. They stay
when Jaeger forgets its traces, for example after ddev restart.

  flatline save <project> <name> [page … | id,id,…]

Without pages: every page that Jaeger has and that answered with status 2xx. With trace IDs exactly
those loads, of one page or more.

  --last 3    of each page the last 3 loads, instead of 5
  --replace   replace a set that has this name already

  flatline save my-site before
  flatline save my-site before /news www.my-site.ddev.site/contact --last 6

A name has letters, digits, - _ and . in it. One that could be a trace ID, such as a1, can’t be used.
The sets are in ~/Library/Application Support/Flatline/sets, where only you can read them: a trace
can hold customer data. flatline sets removes them.";

const SETS: &str = "\
Lists the sets of loads that you saved with flatline save.

  flatline sets <project>

  --remove before   remove this set
  --json            for scripts";

const SKILL: &str = "\
Tells a coding agent how to find what is slow with Flatline, and how to check a fix.

  flatline skill             print it
  flatline skill --install   write it to ~/.claude/skills/flatline/SKILL.md, for Claude Code

Installing replaces an earlier version of this skill, also when you changed something in it. It
doesn’t touch another skill in that place. After that, ./install.sh of Flatline keeps it up to
date, and ./install.sh --uninstall removes it.";

/// Of one command, or of all when there is no such command.
pub fn of(command: Option<&str>) -> &'static str {
    match command {
        Some("web") => WEB,
        Some("requests") => REQUESTS,
        Some("inspect") => INSPECT,
        Some("compare") => COMPARE,
        Some("capture") => CAPTURE,
        Some("functions") => FUNCTIONS,
        Some("summary") => SUMMARY,
        Some("save") => SAVE,
        Some("sets") => SETS,
        Some("skill") => SKILL,
        _ => ALL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_help_of_its_own() {
        let commands = ALL
            .lines()
            .filter_map(|line| line.strip_prefix("  flatline "))
            .filter_map(|rest| {
                let word = rest.split_whitespace().next()?;
                word.starts_with(|c: char| c.is_ascii_lowercase()).then_some(word)
            });
        let mut seen = 0;
        for command in commands.filter(|word| *word != "open") {
            let help = of(Some(command));
            assert_ne!(help, ALL, "{command}");
            assert!(help.contains(&format!("\n  flatline {command}")), "{command}");
            seen += 1;
        }
        assert!(seen >= 8, "{seen}");
        assert_eq!(of(None), ALL);
    }

    #[test]
    fn fits_a_terminal() {
        for command in [
            None,
            Some("web"),
            Some("requests"),
            Some("inspect"),
            Some("compare"),
            Some("capture"),
            Some("functions"),
            Some("summary"),
            Some("save"),
            Some("sets"),
            Some("skill"),
        ] {
            let help = of(command);
            for line in help.lines() {
                assert!(line.chars().count() <= 101, "{line}");
            }
        }
    }
}
