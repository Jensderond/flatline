# Flatline: spec

Status: approved by the user. Written 2026-12-25.

Flatline is a native Mac app, with the same UI in the browser, that shows what makes a page of a local PHP site slow.
It reads the traces that the `ddev-otel-apm` add-on records and turns them into a
ranked list of findings in plain language. The trace is there as evidence.

**Why not just Jaeger?** Jaeger shows every span and leaves the conclusion to you.
Flatline gives the conclusion first.

**User:** a PHP developer (Craft, Laravel) working on a local DDEV site, with the
browser and editor open next to it.

## Core flows

1. **See what is wrong.** Open Flatline. It selects the running project with the
   newest request. Load a page in the browser; the request appears by itself within
   3 seconds, with its findings ranked by how much time they cost.
2. **Understand one finding.** Select it. See the full SQL or the template name, how
   often it ran, what it cost, and where in the request it happened.
3. **Check a fix.** Pin the request, change the code, reload the page. Flatline
   compares the new request with the pinned one: what got better, worse, or is gone.
4. **Hand it to an agent.** Copy a finding as a prompt for Claude Code.

## Screens

One window, or one browser tab, usable from 900 × 600. Everything works with mouse and keyboard.
The approved mockup, `mockups/index.html`, shows layout, texts and behaviour; where it and
this text differ, this text wins.

### Main screen: findings first

- **Header:** project switcher, request (method, path, status), age, live state.
- **Heartbeat:** the request from start to end as a solid ECG line. Height is the
  activity at that moment; query bursts are spikes. Work that only happens in development
  is drawn low. The costliest causes are labelled on the line, and dashes mark where PHP
  waits for one query or call. Dots mean nothing was measured. Selecting a finding
  highlights its part of the line.
- **Big figure:** total duration, large, with query and span counts below.
- **Layer bar:** a solid bar with drips for database, templates, files, HTTP and
  PHP/other. Drip length is that layer's share of the time. Each moment counts for
  one layer only (the innermost), so the shares add up to 100%.
- **Findings:** what, where, count, cost in ms, share of the request.
- Shortcuts for everything you do often, without a permanent line of key hints.

### Finding detail

Opens beside the list; the heartbeat stays visible. Shows the evidence, a
one-line explanation of why it matters, and the usual kind of fix.

### Requests

Recent requests of the project, newest first: method, path, status, time, queries,
findings. Filter by path. A sidebar, or a drawer in a narrow
window. Page loads and failed requests are followed until you select an older one. While you
read a trace, a comparison or a finding you picked, only a new load of the same page takes
over; others show as "1 newer request".

### Trace

The nested timeline of the request. Repeated spans are folded into one row
("634× INSERT INTO queue"), so a trace with thousands of spans stays readable.
A link opens the same trace in Jaeger.

### Compare

The pinned request next to the current one: duration, duration without outgoing
HTTP, queries, templates, file lookups, and findings that are new, gone or changed.
It says that a difference between two single runs can be noise. A request to another page is
not compared. A finding counts as changed from 25% and
at least 20 ms. Without a finding that explains it, a request only counts as faster or slower
from 25% and at least 25 ms. A finding is gone when it is under its
limit and less than half of it is left: of the time (and at least 20 ms less), and for findings
measured in counts of the count too. "New" is the mirror image. A request
with another outcome (failed, redirected, or with an error the pinned one doesn't have) is shown
next to the pinned one, but nothing is called gone or faster.

## Findings

Starting limits; they live in one place in the code so they are easy to change.

| Finding | Shown when |
|---|---|
| N+1 | the same statement runs ≥ 10 times in a row |
| Duplicate query | exactly the same SQL text, without placeholders, runs ≥ 2 times |
| Repeated query | the same statement runs ≥ 10 times, spread over the request |
| Slow query | one query takes ≥ 50 ms |
| Slow template | self time ≥ 50 ms |
| Template rendered often | the same template renders ≥ 20 times |
| Many file lookups | ≥ 200 lookups, or one path looked up ≥ 10 times |
| Slow or failed HTTP call | ≥ 200 ms, or an error |
| Error | an exception or failed span |
| Unexplained PHP time | a stretch of ≥ 100 ms without any span |

- Ranked by cost in ms; errors come first. Findings of one template that renders in a loop
  stand together under its name with their total, the N+1 first.
- Red ("needs attention") from 15% of the request and 100 ms, and for every error. Counts of
  findings leave out `dev`.
- Every finding says what a fix saves at most: for a loop that is the loop's whole time.
- The same literal query ≥ 10 times is N+1 or repeated, not duplicate. A 5xx answer
  without an exception is an error too.
- A slow template's self time leaves out its queries, calls and file lookups, because
  those are counted in their own findings.
- Statements that belong to the same loop become one finding, so costs aren't
  counted twice.
- What only happens in a dev setup (schema lookups, the Vite ping) is marked `dev`
  and ranked below the rest.
- Traces contain no bound values. A query with `?` is therefore called repeated,
  never duplicate.
- `otel-apm/analyze.php` is the reference for normalizing SQL, detecting loops and
  recognizing dev-only work. For the same trace, Flatline and
  `ddev apm analyze --json` must agree on duration, database time, query count and
  N+1 loops. The analyzer calls every statement that runs ≥ 10 times a loop; Flatline
  splits those into N+1 (in a row) and repeated (spread out). Together they must be the
  same set.

## New data: changes to ddev-otel-apm

Repository: `~/Sites/ddev-otel-apm`. The add-on must keep working without Flatline.

- **Twig:** exact time per rendered template, nested, with the template name.
- **Blade:** the same for Laravel views and components.
- **Files:** the number and time of file checks and reads (`file_exists`, `is_file`,
  `is_dir`, `stat`-like calls, `scandir`, `glob`, `fopen`, `file_get_contents`) with the
  most used paths, and the template they belong to. These are **counted and stored as
  totals**, not as a span per call, because a page can do thousands.
- No change to the project's code or `composer.json`.
- Template spans carry their own self time (`template.self_ms`). Flatline and
  `analyze.php` read that instead of subtracting child spans.
- A separate switch, `ddev apm insights on|off`, off after install, because the extra
  measuring costs time. The app shows whether
  it is on, and measures its overhead on the Craft test site's homepage with and without it.
- If a project doesn't send this data, Flatline says so for that layer. It never
  shows 0.

## Data and connections

- Running projects come from Docker's local socket (DDEV's container labels), because
  `ddev list` is too heavy to repeat; the add-on is recognized by `.ddev/otel-apm`.
- Traces come from each project's own Jaeger, through its query API
  (`/api/v3`, plain HTTP on 127.0.0.1). New requests are found through trace summaries;
  a full trace is only loaded when it is needed.
- Jaeger keeps traces in memory and loses them on `ddev restart`. Flatline stores
  pinned requests on disk; everything else may disappear.
- **Web UI:** a small local server gives the browser what the Mac app reads directly
  (projects through Docker, traces, pinned requests). It listens on 127.0.0.1 only and
  refuses requests from other websites (`Host` and `Origin` checks), because traces can
  hold customer data. The app and the browser share pinned requests.
- Local only: no account, no telemetry, nothing sent to other servers.
- Flatline doesn't start, stop or change projects in this version.

## States

| Situation | What the app shows |
|---|---|
| No running projects, or Docker is off | says so, and keeps checking |
| Project without the add-on | the install command, ready to copy |
| PHP older than 8.2 | that tracing doesn't support it |
| Tracing is off | `ddev apm on`, ready to copy |
| No requests yet | a flat line, and "load a page" |
| Request without findings | a flat line, and what was checked |
| Trace still coming in | partial figures, marked as such |
| Jaeger stops answering | last data stays, marked as old |

## Design

A real desktop app, not a terminal. From Vitals (`~/work/vitals/docs/dashboard-dark.png`,
`look.blood`) it takes the theme and colors, and motifs where they help, such as the
heartbeat and the drips. Layout, typography, spacing and controls are those of a good
native desktop app. Dark only in this version.

| Role | Color |
|---|---|
| Ground | `#0f0506` |
| Panel, area under the line | `#1d090c` |
| Text | `#f0d9d4` |
| Secondary text | `#ad7f7c` |
| Grid | `#47171b` |
| Line, big figures, keys | `#ff3b47` |
| Needs attention (filled) | `#c30f23` |
| Selected row | `#4d0e17` |
| Second series | `#d9b3a8` |

- Sofia Sans for text and controls, Geist Mono for code, both bundled (SIL Open Font License); monospace only for SQL, paths, code
  and figures that must line up. No character grid.
- Visible, clickable controls with hover, focus and pressed states; keyboard shortcuts are
  an extra, shown in tooltips or menus.
- **A filled red tile means "needs attention"** and is used for nothing else.
- Layers are told apart by label and position, not by extra colors.
- Motion: the line draws itself once for a new request. No looping animation;
  follows the system's reduced motion setting.

### App icon

One idea for the macOS app icon and the favicon, chosen by the user from three clearly different
designs that had one round of improvements. It must work large, in the Dock next to other Mac
icons, and at 16 and 32 px on light and dark browser tabs. The favicon may be a simplified
drawing of the same idea.
The user chose Pixel Deadpan: the flat line is the eyelids of two tired eyes, not impressed by
your page, drawn in a few square blocks. The same face is the mark next to the name in the UI.

## Technology

- Rust with [Rune](https://github.com/anomalyco/rune), pinned to one revision of `dev`:
  `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`.
- One codebase for the Mac app and the web UI. The Mac app comes first.
- macOS on Apple Silicon. Rune supports other platforms; they aren't tested here.
- The web UI is checked in Chrome and Safari.
- Checked through Rune's headless mode (screenshots, element tree, scripted input)
  as well as in the real app.

## Not in this version

EXPLAIN, re-running requests from the app, CLI and queue runs, production or staging,
other Jaeger servers, using the web UI from another computer or phone, light mode, Windows and Linux, signing and auto-update.

## Unverified: test these first

Outcomes are in `LEARNINGS.md`. 1, 2 and 4 are confirmed through route 1. 3 is met:
about 3% on the Craft test site's homepage. 5 is confirmed on
processor time and still has to be watched on an unlocked screen. 6 is confirmed. For 7,
Jaeger's API is light enough and `ddev list` is not. 8 is confirmed in Chrome and in
WebKit; Safari itself still has to be seen.

1. The distro's PHP extension can hook Twig and Blade rendering from outside the
   project, without Composer.
2. It can hook PHP's built-in file functions. Files loaded with `include` and by the
   autoloader are not function calls and are probably not countable this way.
3. The cost of those hooks on a page with thousands of calls is acceptable (aim:
   under 10% of the request time).
4. Self time can be computed correctly for Twig templates that extend, include or
   embed others.
5. Rune draws a trace of 3,000+ spans smoothly.
6. A native app can reach Jaeger through DDEV's local HTTPS certificate.
7. `ddev list` and Jaeger's API are light enough to check every few seconds.
8. Rune's web target can carry this app in current browsers, including the large trace, text
   input, copying and links. If not, report the alternatives before building the web UI.

If 1, 2 or 3 fails, **keep improving the add-on until it can do it**; dropping the data
or falling back to sampling is not the answer. Routes to try, simplest first:

1. hooks through the distro's extension;
2. PHP code of our own that the add-on loads before each request (`auto_prepend_file`),
   for example to wrap Twig, Blade or file access;
3. a small PHP extension of our own, built into the add-on's web image. This could also
   count files loaded with `include` and the autoloader.

Report each change of route in one line. Come back to the user only if all routes fail,
or if the only way left breaks a rule in this spec, such as changing a project's code.

## Done means

- On the Craft test site's homepage, Flatline shows the known loops on `queue` and
  `imagetransformindex`, and agrees with `ddev apm analyze --json` as described above.
- A fresh Laravel app with a deliberate N+1, a slow Blade view and many file lookups
  gets a finding for each.
- The add-on records exact Twig and Blade times and file lookups on both test sites.
- A new page load appears within 3 seconds, without touching the app.
- Compare shows a fixed problem as gone.
- The web UI does the same in a browser: findings, detail, requests, trace, compare and copy,
  with new page loads appearing by themselves. Another website can't read its data.
- Every state in the table above has been seen on screen, in the app and in the browser.
- The icon the user chose is in the app and in the browser tab.
- The README starts with the logo, the name with one line on what Flatline does, and a
  screenshot of the finished app with clear findings (lab or made-up data). It looks good on
  GitHub in light and dark mode. Then it explains how to build, install and use the Mac app and
  the web UI.

## Working agreements

- **How it is built:** with the user's `/orchestrate` skill, started once this spec is
  approved. One orchestrator session delegates all work to implementer agents and
  reports back to the main session. It starts with mockups. Because the repository is
  new, it works directly in `~/work/flatline` instead of in a worktree.
- **Plan:** write `PLAN.md` and carry straight on, no approval needed. Mockups do need
  the user's approval.
- **Git, app:** `~/work/flatline`, with a **private** repository `Jensderond/flatline` on
  GitHub. One commit per finished piece, pushed after each. No attribution lines.
- **Git, add-on:** work on a branch in `~/Sites/ddev-otel-apm`. Commit locally; pushing
  to GitLab or opening a merge request needs a yes.
- **Test sites:** a Craft site and a new throwaway Laravel app. The build may start and
  restart these and install the changed add-on in `.ddev`. Commit nothing in the Craft test site, and
  restore its `.ddev` files at the end. Touch no other projects.
- **Access:** the existing `gh` login and local DDEV. No other keys or servers.
- **Runs:** on the user's Mac, built from source. No deploy.
- **Always ask first:** pushing to GitLab, making the repository public, deleting anything
  the build didn't create, sending anything to others.
- **Private data:** no customer traces, SQL, URLs or screenshots in the repository. Test
  data and README images come from the throwaway Laravel app or are made up.
