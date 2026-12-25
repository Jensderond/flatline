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
