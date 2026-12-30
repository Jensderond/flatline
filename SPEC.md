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
- **A part of the request:** dragging over the heartbeat shows only that part, as wide as the
  whole was. The findings and the rows of the trace are those that happen in it; a repeat counts
  the runs that are left. The big figure, the layers and the cost of a finding stay those of the
  whole request. The part is named beside the tabs. That button, a double-click on the heartbeat
  and Esc show everything again, and so does another request. Dragging in a part goes further in.
  A comparison is always about whole requests.
- **Big figure:** total duration, large, with counts of queries, spans, templates and file
  lookups beside it, and the size of the answer when the trace has it.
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

Images and files that a page asks for by itself (Craft's image transforms, `.jpg`, `.mp4`, `.js` and so on) come after
it, and reach PHP when they are missing. Two or more of them, with no page load in between, are one row with the tag
"background": how many, how many failed with which status, and the longest time. It opens to show them one by one. They
never take over the window and aren't announced as newer, also not when they fail. Other background work, such as
`/api/` or Craft's queue, keeps its own rows.

A project can have several sites. When the list has requests of more than one, the host stands above the first request
of each run of the same site, and in the toolbar. The filter looks in the host too, and the same path on another host is
another page, also for following, pinning and comparing.

### Trace

The nested timeline of the request. Repeated spans are folded into one row
("634× INSERT INTO queue"), so a trace with thousands of spans stays readable.
A link opens the same trace in Jaeger.

### Compare

The pinned request next to the current one: duration, duration without outgoing
HTTP, queries, templates, file lookups, size, and findings that are new, gone or changed.
It says that a difference between two single runs can be noise. A request to another page
(method and path) is not compared; other values after the `?` are mentioned. A finding counts as changed from 25% and
at least 20 ms. For a loop, a template that renders often and file
lookups less than 20 ms will do when their count moved the same way, by 25% and at least 5: counts have no noise.
A request counts as faster or slower from
10% and 5 ms when a finding explains it, and otherwise from 25% and 25 ms. When a small page is "about as fast" while its
figures moved by 25% or more, a sentence says that this is within the noise. A finding is gone when it is under its
limit and less than half of it is left: of the time, and for findings
measured in counts of the count too. When it is "about as fast", another number of queries, template renders or file
lookups (from 1%) is said with it: that is no noise. "New" is the mirror image. A request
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
| Unexplained PHP time | a stretch of ≥ 100 ms without any span; samples of PHP functions are none |
| Schema lookups (`dev`) | the page asks the database for its table structure |
| Asks which tables exist | the page asks for the names of tables. Not `dev`: a module that looks for its own table does that on a live site too |
| Full page for a missing file | status 404 with ≥ 20 template renders, for what browsers and scanners ask by themselves, such as `/a.jpg`, `/.env` or `/wp-login.php`. Not for a document |
| Large page | an answer with status 2xx is ≥ 500 kB of HTML, before compression |

- Ranked by cost in ms; errors come first. Findings of one template that renders in a loop
  stand together under its name with their total, the N+1 first.
- Red ("needs attention") from 15% of the request and 100 ms, and for every error. Counts of
  findings leave out `dev`.
- A finding with something to gain says what a fix saves at most: for a loop that is the loop's
  whole time.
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

- A loop of only `GET_LOCK` and `RELEASE_LOCK`, or PostgreSQL's advisory locks, is about "locks" and not about "database".
- An N+1 or repeated query on `queue` or `imagetransformindex` in Craft is about images that aren't there. The advice is
  to get the uploads first, not to change the code.
- A large page has its size where others have their cost in ms: how long a browser needs for it isn't in the trace. So it
  comes after the findings that cost time, is never red, and doesn't explain why a request is faster. In compare it is gone
  under the limit with less than half of it left, and changed from 25%. Other answers, such as downloads and JSON, only show
  their size.
- Many file lookups name the path that is looked up most. When over half of the lookups that are known are in `vendor`,
  `storage` or the folders for templates, the advice says that the framework does this.
- Files of the site that are read at least 10 times after they had already been read are named, with the template that looks
  them up most. How often others read them isn't recorded, so the texts don't say that this template does all of it. The
  finding of that template says it too. Only reads count for this, not checks. The advice is to read each once per request:
  showing fewer items would hide the cause.

## Commands

For scripts and coding agents; the window can do more. `flatline <command> --help` has the options.

- `requests`: the last requests, with a trace ID, host and time each. For one page also the middle time.
- `inspect`: the findings of one request, by trace ID or as the newest load of a page. Numbered, so that `--prompt 1`
  gives the prompt of the first. `--findings` leaves out the trace, also in the JSON.
- `compare`: two requests, or two sets of loads, of which it takes the ones in the middle. With at least 3 loads on each
  side, only whether the times of the sets overlap decides if it says faster or slower. When both sides weren't loaded in
  turns and the difference is under 25%, it says that something else can explain it too. A load with an incomplete or too
  large trace is left out and named, while there are others. It also lists every query that ran
  more or less often, because what took the place of a loop is no finding. When the times don't differ clearly, it starts
  with the numbers of queries, renders and lookups that do: only those where no load of one side reaches the other,
  and without queries that only run in development when one side has more of those.
- `summary`: the findings of all pages added up, each page with one load: the middle one of its last 5. What one fix solves
  is one row: a template, or the queries on one table in one template. Mostly the framework's own file lookups come after
  the rest. Also templates by their own time, and files that are read again and again.
- `save`: keeps the last loads of all pages, of some, or exact trace IDs under a name. Of each page the whole trace of the
  middle load and the figures of the others, readable only by the user. A name can't be a trace ID.
- `compare` with such a name: every page with the same page of another set, or with its newest loads since then, as many as
  were saved. Which pages are faster or slower, the sums, each finding over all pages, and what was left out and why. It
  says how many pages differ by chance with 3 loads. `--page` shows one page in full.
- `sets`: lists the saved sets, or removes one.
- `capture`: loads pages with two versions of the code in turns, switched by two commands of the user that run in the
  folder of the project, and compares them. A round has both versions: before after, after before, and so on. The commands
  have to work from either version and twice in a row, so `git stash`, patches and `git switch -` are refused. It warns of uncommitted changes when
  a command switches with git. After each switch
  it waits 3 s and loads each page 3 times without a trace. It reads the traces after each 40 loads, because Jaeger keeps
  100. Of each round the quickest load of each side counts, out of as many loads of both: other work only ever adds time.
  Faster or slower takes at least 6 rounds that all say the same, and 1% of difference; by chance that happens once in 32
  times. Over all pages it takes the typical change of each round, and not the number of pages, because drift moves all
  pages together. It names the pages that became slower.
  The site ends on the version after the change, also when it is stopped, something fails or Flatline itself crashes. A
  command that runs is finished first, because a switch that is cut off leaves files of both versions, and `--check` runs
  once more at the end. Complete rounds are kept under another name. It stops at an error page, except 404 and 410, and
  only loads pages that are on this computer. `--check` shows whether the commands switched anything, `--unchanged` names a
  page that has to stay the same.
- `functions`: which PHP functions take the time of a page, from the samples of its last 20 loads. The samples are counted,
  because adding up the lengths of their spans misses what is called often and is quick each time. Each function has its
  time with all that it calls, how far off that easily is, and the template it runs in most. One that is nearly always
  part of another stands below it. Left out: what every page goes through (the framework that passes on the request, compiled
  templates), and waiting for the database and other servers. It says when there are too few loads, when loads lost their
  samples or a part of their data (those are left out), when samples are closer together than 10 ms, and how to turn
  sampling on and off. Without a page it adds up the loads of all pages, and says on how many pages each function was seen.
  Only on the command line.
- The commands look back 1,000 requests, for who lets Jaeger keep more than 100.
- `skill`: a skill for coding agents. It is only written to `~/.claude/skills` when asked for with `--install`.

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
  measuring costs time. The app shows whether it is on. It added
  about 3% on the Craft test site's homepage.
- If a project doesn't send this data, Flatline says so for that layer. It never
  shows 0.
- **Size:** the bytes of the answer's body before compression (`http.response.body.size`) with its `Content-Type`, on the
  request's own span. The add-on leaves it out when it isn't certain, and older versions don't have it. Then Flatline says
  nothing about size.

## Data and connections

- Running projects come from Docker's local socket (DDEV's container labels), because
  `ddev list` is too heavy to repeat; the add-on is recognized by `.ddev/otel-apm`.
- Traces come from each project's own Jaeger, through its query API
  (`/api/v3`, plain HTTP on 127.0.0.1). New requests are found through trace summaries;
  full traces are loaded for the requests
  in the list, to show their findings.
- **Very large traces:** a trace with more than 50,000 spans, or more than 128 MB, isn't read. A question may not make
  Jaeger copy more than those 50,000 spans either, because it copies whole traces for a summary too. When it would,
  Flatline only asks for the requests' own spans, until that period is over. Requests that are still coming in are then
  not shown until they are complete. A trace that grows is read again when it has doubled, is complete or stops growing,
  and not at every look.
- Jaeger keeps traces in memory and loses them on `ddev restart`. Flatline stores
  pinned requests and saved sets on disk; everything else may disappear.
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
| Trace too large to read | the request with its time and number of spans, that it is too large to analyse, and the link to Jaeger; it can't be pinned |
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
- Projects have a number, by name: `⌘1` to `⌘9` go there. Holding `⌘` for 0.3 s shows the list with those keys, and
  letting go closes it without switching. It stays away when another key comes first (`⌘C`, `⌘Tab`), with one project, and
  while a menu or the overview of shortcuts is open. A project keeps its number while the list is open. In a browser `⌘`
  and a number belong to the tabs, so there it is `S` and then the number.
- An arrow key that is held moves at an even pace: the time between two steps is a whole number of frames.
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

## Releases and updates

- Releases are on GitHub: `Flatline.dmg` for people, and an archive with `latest.json` for the app itself. They are signed
  by Redkiwi B.V. and checked by Apple (notarized). `scripts/release.sh` makes them.
- **Flatline updates itself**, because hardly anyone does it by hand. It looks for a new version when it starts and every
  4 hours, downloads it, and puts it in place when it quits. A button in the toolbar does it at once. `flatline web` puts
  it in place for its next start. The commands that print an answer never look.
- It only takes an app that Apple has checked, with the same name and signed by the same team. If the new version doesn't
  open, the old one comes back.
- What someone built from the source never replaces itself.

## Not in this version

EXPLAIN, loading pages from the window, saved sets in the window, re-running requests from the
app, traces of CLI and queue runs, production or staging,
other Jaeger servers, using the web UI from another computer or phone, light mode, Windows and Linux.

## Tested beforehand

The assumptions this design rested on were tested before building; outcomes and figures are in
`LEARNINGS.md`. Hooks through the distro's own extension turned out to be enough for templates and
files. Still to be seen by a person: smooth scrolling on an unlocked screen, and Safari itself.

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
- **Git, app:** `~/work/flatline`, with the repository `Jensderond/flatline` on
  GitHub, private while it was built and public since its first release. One commit per finished piece, pushed after each. No attribution lines.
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
