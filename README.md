<img src="docs/logo.svg" width="112" alt="The Flatline icon: two tired eyes with a flat line for eyelids">

# Flatline

Flatline shows what makes a page of your local PHP site slow. Load the page in
your browser, and a moment later you see what cost the most time and how to fix
it.

![The Flatline window: a page of 1.73 seconds with its time line, the findings with the most expensive one first, and next to them an N+1 query with why it matters, the usual fix and its SQL](docs/findings.png)

It is a Mac app that also runs in your browser, for Craft, Laravel and other PHP
sites in [DDEV](https://ddev.com). It reads the traces that the
[`ddev-otel-apm`](#the-ddev-otel-apm-add-on) add-on records.

## What it finds

| Finding                  | Shown when                                                       |
| ------------------------ | ---------------------------------------------------------------- |
| N+1 query                | the same query runs 10 times or more in a row                    |
| Repeated query           | the same query runs 10 times or more, spread over the page       |
| Duplicate query          | exactly the same query, values included, runs twice or more      |
| Slow query               | one query takes 50 ms or more                                    |
| Slow template            | a Twig or Blade template takes 50 ms or more of its own          |
| Template rendered often  | the same template renders 20 times or more                       |
| Many file lookups        | PHP looks up 200 files or more, or the same one 10 times or more |
| Slow or failed HTTP call | a call to another server takes 200 ms or more, or fails          |
| Error                    | an exception, a query that fails, or an answer with a 5xx status |
| Unexplained PHP time     | PHP is busy for 100 ms or more without a query, template or call |
| Large page               | the page has 500 kB of HTML or more, before compression          |

The most expensive finding comes first, and errors come before everything else.
Red means that it needs attention. What only happens on a development site, such
as a call to Vite, stands apart at the bottom.

## Installation

You need:

- a Mac with Apple Silicon and macOS 13 or newer
- a DDEV project with the [add-on](#the-ddev-otel-apm-add-on)

[Download Flatline](https://github.com/Jensderond/flatline/releases/latest/download/Flatline.dmg),
open the file, and drag Flatline to Applications.

### The `flatline` command

To use Flatline [in your browser](#in-your-browser) or
[in a terminal](#in-a-terminal-or-a-script), put its command in a folder on your
PATH, such as `~/.local/bin`:

```bash
mkdir -p ~/.local/bin
printf '#!/bin/sh\nexec /Applications/Flatline.app/Contents/MacOS/flatline "$@"\n' > ~/.local/bin/flatline
chmod +x ~/.local/bin/flatline
```

### Updates

Flatline updates itself. It downloads a new version in the background and says
so. The new version installs when you close Flatline, or right away when you
click **Update** at the top of the window. `flatline web` installs it for the
next time you start it.

It only accepts a version that Apple has checked and that is signed by the maker
of the one you have. To turn updates off:

```bash
defaults write nl.jensderond.flatline DisableUpdates -bool true
```

### Build it yourself

This needs [Rust](https://rustup.rs) 1.99 or newer, installed with `rustup`, and
Apple's command line tools (`xcode-select --install`):

```bash
git clone https://github.com/Jensderond/flatline.git
cd flatline
./install.sh
```

This puts `Flatline.app` in `/Applications`, or in `~/Applications` if you can't
write there, and the `flatline` command in a folder on your PATH. The first
build takes about 5 minutes and 3 GB of disk space, most of it in `target`,
which you can delete afterwards. Set `FLATLINE_APPS` or `FLATLINE_BIN` to choose
other folders.

What you build yourself doesn't update itself. Run `git pull` and `./install.sh`
again.

### Uninstall

Move Flatline from Applications to the Trash, and remove the command:

```bash
rm ~/.local/bin/flatline
```

Your pinned requests and saved sets stay in
`~/Library/Application Support/Flatline`, which you can delete too. If you built
Flatline yourself, `./install.sh --uninstall` removes the app and the command,
and `./install.sh --uninstall --pins` also your pinned requests and saved sets.

## The `ddev-otel-apm` add-on

The add-on records what PHP does while it makes a page. It needs DDEV 1.24.3 or
newer and PHP 8.2 to 8.6, and changes nothing in the code of your site. It has
[its own repository](https://github.com/Jensderond/ddev-otel-apm).

Run this in the folder of your site:

```bash
ddev add-on get Jensderond/ddev-otel-apm
ddev restart
ddev apm insights on
```

The last command also measures templates, file lookups and the size of the page.
Without it Flatline shows everything else, and says that it didn't measure
templates and files.

`ddev apm off` turns tracing off and `ddev apm on` turns it on again. If
something is missing or off, Flatline says so and gives you the command.

## Usage

Open Flatline from Applications or with `flatline`, and load a page of your
site. The page appears by itself within 3 seconds.

The line at the top is the page from start to end: high where a lot happens, and
dashed where PHP waits for one query or call. Select a finding to see where in
the page it happened, why it matters, how much a fix can save, and its SQL or
template.

Drag over the heartbeat to see only that part of the request, with what ran and
what was found in it. Double-click the heartbeat, or press Esc, to see all of it
again.

The **Trace** tab shows everything that ran, in order. Press Enter on a finding
to see it there:

![The Trace tab: the templates and queries of the page below each other, with bars that show when they ran, and the queries of the N+1 marked](docs/trace.png)

### In your browser

```bash
flatline web
```

This opens the same window at `http://127.0.0.1:4170`, until you press Ctrl+C.
Use `--port 5000` for another port and `--no-open` to leave your browser alone.
Only your own Mac can reach it, and other websites can't read it.

### Check a fix

Press `P` to pin a request, change your code, and load the page again. The
**Compare** tab shows what is gone, better or worse:

![The Compare tab: the page is 0.66 seconds faster than the pinned one, the N+1 query is gone, and two other findings are better](docs/compare.png)

Two loads of the same page always differ a little, so load it a few times before
you trust a small difference.

### Copy for Claude Code

Press `C` on a finding to copy it as a prompt: what is wrong, where, the SQL and
the usual fix. Paste it in Claude Code, in the folder of your site.

### Shortcuts

| Key         | Action                                 |
| ----------- | -------------------------------------- |
| Up, Down    | Select a finding or a request          |
| Left, Right | Go to the requests, or to the findings |
| `F` `T` `D` | Show the findings, trace or compare    |
| Enter       | Show the finding in the trace          |
| Esc         | Go back                                |
| `C`         | Copy the finding for Claude Code       |
| `P`         | Pin this request                       |
| `N`         | Go to the newest request               |
| `/`         | Filter the requests                    |
| `S`         | Switch to another project              |
| `⌘1` … `⌘9` | Go to a project, or hold `⌘` to choose |
| `O`         | Open the request in Jaeger             |
| `?`         | Show all shortcuts                     |

In a browser, `⌘` with a number goes to another tab. There you press `S` and then
the number.

### In a terminal or a script

These commands take the name of a running DDEV project:

```bash
flatline requests my-site                    # the last requests, with their trace IDs
flatline inspect my-site /news --findings    # what made the newest load of this page slow
flatline inspect my-site /news --prompt 1    # finding 1 as a prompt for Claude Code
flatline compare my-site <before> <after>    # what got better or worse, by trace ID
```

If the project has several sites, put the host before the path:
`www.my-site.ddev.site/news`.

One load says little about time. Load the page at least 3 times before and after
your change, and compare the sets. `--ids` prints the trace IDs the way `compare`
takes them, as `id,id,id`:

```bash
flatline requests my-site /news --last 5 --ids
```

Add `--json` to any of them for a script. With `inspect`, also add `--findings`:
without it you get the whole trace, which is long.

`flatline compare --help` explains the options of `compare`, and so on for each
command.

### Which PHP functions take the time

Queries and templates don't say what a plugin does in PHP. For that the add-on
can write down every 10 ms what PHP is doing. Turn it on in the folder of your
site:

```bash
ddev apm functions on
```

This needs version 1.2.0 of the add-on. `flatline functions --help` says how it
goes with an older one.

Load the page 20 times, and add up what was seen:

```bash
flatline functions my-site /news
```

This lists the functions with about how long each takes, and in which template
that is. It is an estimate: more loads make it better. Without a page it adds up
all pages, which finds what is small on one page and happens on every page.
Sampling makes pages slower, so turn it off when you are done, with
`ddev apm functions off`.

### All pages at once

A small template on every page can cost your site more than the slowest query of
one page. Load the pages that matter, and add up their findings:

```bash
flatline summary my-site
```

To check a change on all those pages, load each of them 6 times and save the
last 5 loads under a name. Change your code, load the pages again, and compare:

```bash
flatline save my-site before
flatline compare my-site before
flatline compare my-site before --page /news    # everything about one page
```

It says which pages are faster or slower, and what became of each finding on all
pages together. A saved set stays after `ddev restart`. `flatline sets my-site`
lists what you saved, and `--remove before` deletes a set.

### Small gains: load both versions in turns

When you load all pages before your change and then all pages after it, something
else that your Mac does in between can look like a gain. `flatline capture` loads
both versions in turns, so that it slows down both. Give it the commands that
switch your site to each version:

```bash
flatline capture my-site menu --before 'git switch main' --after 'git switch menu' / /news /contact
```

The commands run in the folder of your site. Flatline switches, warms up, loads
and compares, six rounds long. A page counts as
faster only when it was faster in every round, and the first line says how the
typical page did. That way it can find a gain of a few percent.

Both commands have to work from either version, also twice in a row. Commit your
work first, and switch between branches: `git switch` takes uncommitted changes
along. `git stash`, patches and `git switch -` are refused, because they do
something else each time.

`flatline capture --help` has the rest, such as pages behind a login and a page
that shouldn't change.

### For Claude Code and other agents

`flatline skill` prints how an agent can find what is slow and check a fix. This
installs it for Claude Code, in `~/.claude/skills/flatline`:

```bash
flatline skill --install
```

Flatline keeps it up to date after that. Delete the folder to remove it.

## How it works

1. The add-on records every query, template and HTTP call of a page as a trace,
   and counts the file lookups. It keeps the last 100 traces in
   [Jaeger](https://www.jaegertracing.io), in a container next to your site.
2. Flatline asks Docker which DDEV projects are running, and asks Jaeger for new
   traces. When it starts, it reads the last 20.
3. It puts the queries of one loop together, finds out how much time each
   problem costs, and sorts them.

Pinned requests and saved sets stay in `~/Library/Application Support/Flatline`,
where only you can read them. The others are gone after `ddev restart`.

### What leaves your Mac

Nothing about you or your sites. Flatline has no account and no statistics, and
reads your sites only from Docker and Jaeger on your own Mac. Every 4 hours it
asks GitHub whether there is a new version, so GitHub sees your IP address and
the version you have.

A prompt that you copy can contain SQL, paths and error messages of your site,
so where you paste it is up to you.

## Limits

- Flatline is for local DDEV sites, not for production. It shows pages and other
  web requests, not commands or queue jobs.
- Tracing makes a page slower: a heavy page by about a third, a small one
  sometimes by more. Use the times to compare, not as the real speed of your
  site.
- A fatal error or uncaught exception in plain PHP isn't shown when PHP prints
  it on the page (`display_errors`, on in DDEV): the page then has status 200,
  and the trace holds no sign of the error.
- Files that PHP loads with `include` or the autoloader don't count as file
  lookups.
- The size of a page is that of its HTML before compression, without its images,
  styles and scripts. An older version of the add-on doesn't measure it, and for
  some answers it isn't known: then Flatline doesn't mention it.
- Flatline doesn't run your queries again, so it can't tell you which index is
  missing.
- It is only tested on Apple Silicon, and only has dark colors.

## Building and testing

`./install.sh` builds everything. To work on the code, use Cargo directly:

```bash
scripts/build-web.sh           # the page of `flatline web`; not needed for the app
cargo run -p flatline          # the window
cargo test --workspace
cargo clippy --workspace --all-targets
```

These scripts do the rest:

- `scripts/bundle.sh` makes `target/Flatline.app` without installing it.
- `scripts/try-update.sh` tries whether Flatline can replace itself, on your own
  Mac.
- `scripts/release.sh` makes a release, and `scripts/release.sh --publish` puts
  it on GitHub. Set the version in `Cargo.toml` and write what is new in
  `docs/releases` first.
- `scripts/readme-images.sh` draws the images above again, from made-up data.
- `scripts/licenses.py` writes the list of licenses again after a change of
  dependencies.
- `scripts/compare-with-analyzer.py` checks Flatline against `ddev apm analyze`
  and against its own count from the raw traces (`scripts/recount.py`), on
  running projects.

### Where to find what

`crates/core` turns a trace into findings and knows nothing of screens.
`crates/flatline` is the program, `crates/ui` draws the window, and `crates/web`
is what `flatline web` adds to that. A request takes this route:

1. `flatline/src/live.rs` follows Docker and Jaeger, through
   `core/src/docker.rs` and `feed.rs`.
2. In `core/src`, `trace.rs` reads the spans, `model.rs` tells what they are
   (queries, templates, calls), `findings.rs` finds the problems, and `texts.rs`
   writes about them. `analysis.rs` holds the result.
3. `live.rs` puts the requests in a `Snapshot`. `ui/src/follow.rs` decides which
   one comes on screen, `state.rs` keeps what is selected, and `view.rs` draws
   it.

| To change              | Look in                                                |
| ---------------------- | ------------------------------------------------------ |
| a limit                | `core/src/limits.rs`                                   |
| a sentence or a prompt | `core/src/texts.rs`                                    |
| a kind of finding      | `Kind` in `core/src/finding.rs`, then `findings.rs`    |
| what compare says      | `core/src/compare.rs`, and `matching.rs` for the pairs |
| a key                  | `ui/src/keys.rs`                                       |
| a color or a size      | `ui/src/theme.rs`                                      |

## License

[MIT](LICENSE). The fonts and libraries inside it have their own:
see [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
