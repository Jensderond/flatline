# Plan

Each piece runs and is checked by someone other than its maker before it is ticked. Riskiest first.
Pieces 2 to 8 follow the mockup and start once the user has approved it.

- [x] **0. Add-on: templates and files.** Branch `feat/template-and-file-insights` in
  `~/Sites/ddev-otel-apm`. Spec: New data. Check: `tests/run.sh --ddev`, lab routes, the Craft test site.
- [x] **1. Core: from trace to findings.** Library without UI: running projects and their state, reading
  Jaeger (summaries, full trace, retry, partial), the span tree with folded repeats, layers, heartbeat
  data, all findings with cost and rank, advice and agent prompt, compare. Plus `flatline inspect
  <project> [trace] [--json]` to see its result without a UI. Spec: Findings, Data and connections,
  layer bar, Compare. Check: unit tests on made-up traces; `./check.py` routes of the lab; equal to
  `ddev apm analyze --json` on the lab and on the Craft test site. Files: `crates/core`, `crates/flatline`.
- [x] **2. Main screen, live.** The Mac app with real data: project menu, requests, heartbeat, figures,
  layers, findings with their detail; new requests appear within 3 seconds. Theme, fonts and shared
  controls. Needs 1. Check: against the mockup, headless and in a real window. Files: `crates/ui`.
- [x] **3. Following and states.** Follow rules, filter, every row of the States table, last data kept and
  marked old. Needs 2.
- [x] **4. Trace.** Nested, folded timeline under the same time axis, 3,000+ spans, link to Jaeger. Needs 2.
- [x] **5. Pin and compare.** Pinned requests on disk, comparison, noise note. Needs 2.
- [ ] **6. Copy, keyboard and controls.** Copy for agent, all shortcuts, menus, tooltips, focus,
  reduced motion. Needs 3, 4, 5.
- [ ] **7. Web UI.** `flatline web`: the same UI through a local server on 127.0.0.1, `Host` and `Origin`
  checks, shared pins, "server stopped" state. Needs 3; an early version right after 2 to
  catch problems with Safari. Check: Chrome and Safari, a foreign website is refused.
- [x] **7b. App icon.** Three different designs, one round of improvements, the user picks; then
  `.icns` and favicon of the chosen one. Source files in `assets/icon`. Runs next to the rest.
- [ ] **8. Finish.** `.app` with icon, one install command, README that starts with logo, one line and a screenshot of
  the finished app (style: Vitals' README; check on GitHub in light and dark), wording,
  resource use when idle, licence of bundled fonts.
- [ ] **9. Final walk.** A fresh agent goes through "Done means" in the app and the browser, full test
  suite and build. Then restore the Craft test site's `.ddev` and clean up.
