# Learnings

What turned out different from, or more precise than, what the spec assumed.

## Add-on (tested 2026-12-25)

- **Twig, Blade and file functions can be hooked through the distro's own extension** (route 1),
  loaded with its `user_bootstrap_php_file` setting. No image rebuild, no project change.
  Render counts matched on Twig 3.0 to 3.32 with PHP 8.2 to 8.6. Exception: Twig 3.8 on PHP 8.4+,
  which generates invalid PHP by itself.
- **File counts are exact** for the hooked functions (278 of 278 known calls). Not counted: `include`,
  the autoloader, and `SplFileInfo`, which Symfony Finder uses.
- **Cost: 7.7 to 10.6%** on top of tracing, measured on a stock Craft and a Laravel page. Tracing
  itself can double the request time on such pages. Not yet measured on a real customer site.
- **Template self time can't be found by subtracting child spans**, because repeated renders are
  folded into shared spans. The add-on records it as `template.self_ms`; read that.
- "Not measured" is recognizable: the root span then has no `insights.parts`.

## Rune, Jaeger and DDEV (tested 2026-12-25)

- **Rune draws 3,200 nested spans at 60 frames/s** with at most 6.9 ms of processor time per frame, in a
  release window. Lists are virtual by default. The screen was locked, so on-screen smoothness is
  still to be watched.
- **Rune fades and springs by default**; use `tx.instant()` wherever we don't want motion.
- **Jaeger 2.23 has no `/api/traces` or `/api/services`** (404). Use `/api/v3/...`.
- `/api/v3/trace-summaries` takes 2 ms when nothing is new, about 9 ms per large trace in the window, so
  the window must be short. A full trace of 2,723 spans is 1.8 MB and takes about 20 ms.
- **`ddev list` costs 0.6 s and a second of processor time per call.** Docker's socket gives the same in 3 ms.
- About a quarter of the traces arrive in steps. Incomplete means: no root span yet, and many spans
  whose parent is missing.
- HTTPS through DDEV's certificate works with `ureq` and its `platform-verifier`; plain HTTP on 127.0.0.1 is simpler.

## Add-on, finished version (2026-12-25)

- Template and file measuring now costs 2.8 to 5.6% on the lab pages, with exact counts.
- **Jaeger can answer HTTP 500 while a trace is still coming in**, about 1 in 20 heavy ones: retry.
- Whether tracing and insights are on is readable on the host in `.ddev/.env.web.otel-apm`.
- Jaeger keeps 100 traces and levels off at 400 MB with traces of 3,200 spans; it was 1.9 GB.

## A Craft site as a test site (2026-12-25)

- `composer install` over a much older `vendor/` crashed halfway on a Composer plugin (GrumPHP with
  amphp) that was being replaced while running. Running it again finished the job.
- A 200 from a PHP site isn't proof that it works: the crashed state answered 200 with an empty page.
  Check the size too.

## Measuring cost on the Craft test site's homepage (2026-12-25)

- 32 requests per mode: median 492 ms without tracing, 644 ms with, 645 ms with templates and files too.
  Paired, the extra measuring adds about 3% (21 ms), well under the 10% aim. Tracing itself adds about 30%.
- Read `template.total_ms` from the root span for totals, and say so when `template.unmeasured` is
  above 0 (templates inside a Fiber or an unread stream).

## Rune in the browser (tested 2026-12-25)

- **One Rune UI can serve both the Mac app and the browser.** Same revision; Chrome and WebKit scroll
  3,200 spans at 60 frames/s and differ in no pixel from the native window. Starts in about 0.5 s, 5.4 MB
  compressed. Without WebGPU it still draws, at about 30 frames/s.
- One binary: Docker, files, Jaeger and the analysis stay native; the browser gets finished snapshots.
- A foreign `Host` or `Origin` gets a 403, also with DNS rebinding from a real Chrome.
- Rune's default `jspi` feature must be off for Safari. WebKit sometimes shows the previous
  frame after a single redraw; to be watched in real Safari.
- The web target is experimental. If it lets us down, a separate HTML front end on the same core
  stays possible, so the core must not depend on Rune.

## Asking Jaeger is not free (2026-12-25)

- **Jaeger stores a trace of every question its API gets**, in the same store of 100. Flatline's polling
  pushed out the real requests within a minute. Fixed twice: the add-on turns `jaeger_query` tracing
  off, and Flatline sends a `traceparent` header that says "not sampled", for older versions of the add-on.
- A 404 that DDEV's router answers itself never reaches PHP, so it never becomes a request in Flatline.

## Noise between two loads of the same code (2026-12-25)

- 5 ms was too small a limit. In 20 unchanged loads of the lab's busiest page, 16 findings "changed", and
  a page of 20 to 47 ms was called faster or slower 18 times. With 20 ms per finding and 25 ms for the
  headline, each on top of 25%, there were no false changes in the last round.

## macOS slows a covered window (2026-12-25)

- With its window fully covered, App Nap made Flatline miss the 3 second limit: stalls of up to 8 s,
  against 0.8 s with App Nap off. Turning it off cost no measurable processor time. A tool that sits behind
  the browser has to ask macOS not to do this.

## Queries that lose their SQL (2026-12-25)

- On pages with more than 512 spans, OpenTelemetry's PDO code can lose the link between running a prepared
  statement and its SQL: 145 of 400 runs in a test. Flatline calls these "Repeated query, unknown SQL"
  and gives no advice that needs the SQL. The add-on now patches that one
  OpenTelemetry file when the web image is built, at no measurable cost. The setting that puts the SQL on
  every span is not an option: it made the distro drop thousands of spans on heavy pages.

## The final fixes (2026-12-26)

- **`php-fpm -i` is recorded as a request**: a span `GET ` with an empty `url.path`. The add-on ran it for `ddev apm`
  and `ddev apm insights on`. It now switches tracing off for that one run, and Flatline leaves out complete traces
  without a path.
- **Reading twenty large traces at the start held up the first page load.** With 3,300 spans each that took 1.3 s in a
  release build and 4 s in a debug build, and nothing else was asked meanwhile. Now the newest page comes first,
  reading stops after 0.3 s, and new requests go before the rest.
- Plain PHP that dies with `display_errors` on leaves no trace of the error: one span, status 200, no event.
- Rune sends a window to the screen together with its first picture, so it doesn't open white.

## Final test (2026-12-26)

- The add-on's own `php-fpm -i` was recorded as a request without a path. Commands that start PHP themselves
  have to do so with tracing off.
- Reading a project's last 20 requests before looking for new ones made a new page wait up to 5 s. The newest
  comes first now, the rest in short rounds: at most 1.3 s on the Craft test site's homepage.
- A fatal error in plain PHP that still answers 200 leaves nothing in the trace, so Flatline can't show it.

## Sites without their uploads (2026-12-28)

- On a local Craft site without its uploads, every page is followed by a handful of `assets/generate-transform` requests
  that answer 500, and 404s for videos and other files, about 40 to 50 ms each. The trace has no exception; Craft's
  log says `FsObjectNotFoundException` with the name of the file.
- Craft can start `queue/run` over the web. One run made a trace of 650,000 spans. While it was there, Flatline used 1.5 GB of memory
  and Jaeger 2 to 3.6 GB. Solved, see below.

## A trace of 650,000 spans (2026-12-28)

Measured with a made-up queue run that grows to 650,001 spans in 30 s, a small page every 5 s, a Jaeger of its own and
`flatline web`. Nothing else asked that Jaeger anything.

| | No Flatline | Before | After |
|---|---|---|---|
| Jaeger's CPU while it grows | 11% | 139% | 25% |
| Jaeger's CPU in the 20 s after it | 0% | 153% | 29%, of which most is counting the spans once |
| Jaeger's CPU when it is there already | – | 133% | 13% |
| Jaeger's memory, at most | 560 MB | 3.2 GB | 1.2 GB for a few seconds, otherwise 670 MB |
| Flatline's memory, at most | – | 3.8 GB | 57 MB |
| A new page appears after | – | 1.3 to 11.4 s, the last not before the end | 0.4 to 1.2 s |

- **It was Flatline.** Jaeger's memory store copies a whole trace for every question that matches it, also for a
  summary: 1.5 to 3.5 s for this one, asked every second. The last hour's long requests were asked for in the same way,
  so it went on after the run had ended.
- A trace matches when any one of its spans does. So one that grows matches every recent period.
- **`/api/v3/spans` copies only the spans that match.** Asking it for spans of the kind `server` gives every request with
  its address, status and time in 0.1 s, whatever the size of the store. It gives no number of spans.
- Jaeger 2.23 refuses a period that starts and ends at the same moment. Ask for one nanosecond more.
- 50,000 spans take Flatline 0.1 s to read and analyse and about 2.4 MB to keep, so the limit is there for Jaeger.
- Looking through 650,000 spans still costs Jaeger 10 to 20% of a core until 100 newer traces have pushed them out.
  Only not recording the queue prevents that. That is up to the add-on: OpenTelemetry's PHP SDK has
  `OTEL_PHP_EXCLUDED_URLS` for it, not tried yet with the distro that the add-on uses.

## Feedback of a coding agent that used the commands (2026-12-28)

- "The last page that was loaded" is useless while someone else browses. An agent has to be able to name the page.
- A trace can miss the span around an HTTP call for good (seen with a search client that uses Guzzle), while the
  request itself is complete. Flatline called such a request incomplete for ever, and left out what a fix saves.
- Craft looks up the same few folders and cache files dozens of times by itself. Advice for the code of the site is wrong
  there, and so is "write all rows of queue with one query" when images are missing.
- The size of the answer isn't in the trace: the add-on has to record that first.
- "Same" for 1,388 → 525 file lookups, because it took less than 20 ms, sent the reader the wrong way. Counts need their
  own limit: they have no noise.
- Craft's Twig always looks whether a template changed, also with dev mode off (`auto_reload` in `View.php`, 5.12). Only
  `{% cache %}` can go on serving the old HTML.

## Feedback on several pages at once (2026-12-29)

- One small partial had 2,247 renders and 0.42 s over 22 pages, and was a small finding on each. Only the sum shows it.
- The add-on already recorded per path which functions looked it up, so a read can be told from a check: of 106 lookups of
  one icon 53 were reads, because Craft's `svg()` first checks whether the file is there.
- "No clear difference in time" as the first words made a certain gain of 6 queries sound like nothing.
- With 3 loads on each side, 2 of the 20 ways to divide them don't overlap: 10% of the pages seem to differ by chance. With
  5 loads that is 2 of 252.
- Asking Jaeger for the requests' own spans costs 0.06 s for 366 requests (7.6 MB), so looking back 1,000 is no problem.

## Which PHP functions take the time (2026-12-29)

- OpenTelemetry's distro for PHP can take samples of the PHP call stack. **Adding up the length of those spans fails**: a
  function that is called often and briefly is missed. Counting the moments works.
- A sample only makes a span when it differs from the one before. A function written in PHP stays open until a later sample
  doesn't see it any more, but one of PHP itself (`finfo_file`) ends at once. So "1 + length" counts the first kind twice. A
  sample that sees only the caller again makes no span at all: that time is where the caller is open and nothing in it is.
- Spans of one sample start some 0.02 ms after each other. Two samples are 10.2 to 13 ms apart when 10 was asked for.
- Against exact times, over 20 loads of a Craft page with a Formie form and icons: 78 ms was found as 71, 42 as 49, 33 as 36,
  24 as 22, 21 as 26, 20 as 16, 19 as 17. Laravel's `Str::markdown`: 25 as 30, on a page of 45 ms.
- Shorter than 10 ms loses data: at 5 ms 1 of 8 traces was whole, at 2 ms none. The cause isn't known.
- The first 30 ms or so of a request have no samples. Dividing that time over the functions came closer than leaving it out
  on the Craft page, and made no difference on the quick one.
- Taking samples costs about 15% (182 to 209 ms), so measure without.
- Turning it on or off works by php-fpm's ini file and a reload, as with insights: 0 samples, 21 for each load, and 0 again.
  The environment variables need `ddev restart`, which also empties Jaeger.

## Two versions in turns (2026-12-30)

From a session that measured one large Craft site for two days: its untraced times of some 70 comparisons, each A B B A, of
9 to 28 pages.

- **Loading one side after the other misleads.** The same code in two blocks of 5 loads, one right after the other, had no
  overlap in 9% of 4,145 pairs, and in 16% of 11,058 pairs that were further apart. Independent loads would give 0.8%. Of
  the neighbours 0.3% were 25% apart or more, and 3.9% were 10% apart.
- **Pages aren't independent of each other.** In 94 of 347 neighbouring blocks at least 9 in 10 pages moved the same way
  without a change. "9 of 9 pages are faster" was wrong for 6 of the 9.
- **The quickest load of a round says more than the one in the middle**, because other work only ever adds time. With 6
  rounds of 3 to 5 loads it found four known gains of 1 to 5%. The middle one missed one of them, because of one busy round.
- Runs without a real change (one with the same code on both sides, two PHP settings without effect) gave no verdict over
  all pages, and 3 of 80 single pages in 4 rounds.
- On a page of my own with 5% less work, 6 rounds of 3 loads found 5.0% while the Mac's load went from 12 to 9. It took 45
  seconds for 4 pages. The page that did the same stayed the same.
- **Ctrl-C reaches every program in the group of the terminal.** A `git switch` of 6,000 files that was cut off left 2,765 to
  5,128 files of the old version, while git said that it was on the new branch and switching back did nothing. So each
  command has a group of its own and is finished first.
- A command that switches runs many times. `git stash pop` took an older stash of the user the second time.
- The quickest of 3 loads against the only one of the other side is "faster" in all 6 rounds in 18% of the cases without any
  change. So each round compares as many loads of both.
- The add-on's extension doesn't turn off PHP's JIT on PHP 8.4: a loop took 81 ms with the extension, with tracing on
  and without it, and 112 ms without JIT.

## Holding an arrow key (2026-12-30)

`cargo bench -p flatline-ui --bench arrows` holds ↓ and ↑ over 100 requests, 20 of them with 3,000 to 10,000 spans, while new
ones come in. `STATE=many` shows the same in the demo. Before and after, on an M4 Pro:

| | Before | After |
|---|---|---|
| A step, 1440 × 900, without a window: p50, p95, p99 | 2.1, 2.7, 3.0 ms | 1.3, 1.9, 2.4 ms |
| The same, 2560 × 1600 | 2.5, 4.0, 4.4 ms | 1.5, 2.1, 2.4 ms |
| A frame in a real window of 2560 × 1500: p50, p95, p99, longest | 3.3, 4.8, 5.9, 24.0 ms | 2.4, 3.7, 4.1, 4.8 ms |
| Steps in it that came one frame after the one before | 237 of 428 | 53 of 318, mostly new requests |

- **The stutter was the rhythm, not the work.** macOS repeats a key every 30 ms at its quickest and a screen of 60 Hz draws
  every 16.7 ms, so the steps came 2, 2, 2, 2 and then 1 frame after each other. `pace.rs` keeps that even, for one
  repeat in ten that falls out.
- Nothing is fetched, read or analysed while stepping: the analyses are there already, and only a pointer is copied.
- Making and laying out all 100 rows of the list was the largest part of a step, though Rune only draws those in sight. With
  `memo` only the two that change are made.
- **Rune fills a shape in a time that is the square of its number of points.** The area under a wide, busy heartbeat took
  1.5 ms. Cut into strips of 16 points it takes next to nothing, and no pixel differs.
- In a real window a frame takes about twice as long as in a benchmark, because the processor rests between two steps. Now
  and then a frame waits 10 to 20 ms for the graphics card without doing anything. That is in Rune.
- Quick enough to leave alone: opening the trace of 10,000 spans (6 ms at most), a row further in it (2 ms), another project
  with 100 requests (3 ms), starting (0.15 s until the first picture), the window at rest (0.25% of a core), the whole app at rest
  (0.3%), and reading a new request of 10,000 spans in the page of `flatline web` (1.9 MB, 2.5 ms outside a browser).
- Not done: making only the rows in sight (`virtual_rows`). It would save part of what is left of a step, which nobody would see.

## ⌘ held (2026-12-30)

- Rune tells which of Shift, Ctrl, Alt and ⌘ are held (`App::on_modifiers`), and that none are when the window loses the focus.
- The Tab of ⌘Tab and keys of the menu bar, such as ⌘Q, never reach the window. macOS does say how long ago a key was pressed
  in any program (`CGEventSource`), without a permission and without saying which one.
- A key handler of Rune that returns false takes back what it changed on screen.

## Updating itself (2026-12-29)

- **Rune has an updater of its own** (`rune-update`): it reads GitHub's releases, checks the signature, swaps the app in one
  step, and puts the old one back when the new one doesn't show a window.
- It stops every other program with the same file, and `flatline web` is the same program. So its name is in
  `excluded_sibling_binaries`.
- Releases only have Apple's signature and no key of our own: a key that gets lost would mean no more updates for anyone.
- To test it, never use the name of the app to quit it: your own Flatline has the same one. Use the process.
- **macOS only lets an app replace itself when macOS opened it.** Started from a terminal, the terminal is the one that
  changes the app, and it isn't allowed to ("Operation not permitted"). Only apps that Apple has checked are protected like
  this, so a local build doesn't show it. That is why `update.rs` lets `open` start Flatline for that step.
- To test with a downloaded app, mark it as Finder does after dragging it (`com.apple.quarantine` with `01c3`). Otherwise
  macOS runs it from a hidden copy that can't be replaced.
