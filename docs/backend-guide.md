# Backend Guide

This is a contributor-focused guide for the Rust backend.

Architecture shape and diagrams live in `docs/architecture.md`. This file is intentionally narrower: what to edit, where to edit it, and how to verify changes safely.

## What this guide is for

Use this guide when you are changing:

- indexing scope and discovery behavior,
- matching/ranking quality,
- SQLite persistence semantics,
- user-declared sources, connectors, and lookbook installs (`core/sources`, `core/engine`),

## Module map (edit targets)

### `core/engine`

- `core/engine/src/config.rs`: tunables, weights, hints, limits.
- `core/engine/src/query.rs`: query parsing and prefixes (`a"`, `f"`, `d"`, `r"`).
- `core/engine/src/search.rs`: search orchestration and result flow.
- `core/engine/src/scoring.rs`: score composition, biases, top-k helpers.
- `core/engine/src/index/mod.rs`: index orchestration.
- `core/engine/src/index/apps.rs`: app discovery and app excludes.
- `core/engine/src/index/files.rs`: file/folder discovery and excludes.
- `core/engine/src/index/settings.rs`: curated System Settings catalog.
- `core/engine/src/lib.rs`: bootstrap, cache refresh, integration surface.
- `core/engine/src/index/sources.rs`: indexing declared source blocks.
- `core/engine/src/sources.rs`: what a declared row does (its block, Enter, `then` targets, preview, the Extend inventory).
- `core/engine/src/connectors.rs`: the long-lived processes behind `connect` blocks.
- `core/engine/src/lookbook.rs`: reading a lookbook entry before installing it, and installing it. No network: the shell fetches.
- `core/engine/src/refcon.rs`: the reference connector (`refcon` binary), also the connector test fixture.

### `core/sources`

- `core/sources/src/def.rs` / `load.rs`: parsing a declaration and reading the sources and connectors directories.
- `core/sources/src/connect.rs`: the connector wire protocol (frames only; the engine owns the process).
- `core/sources/src/check.rs`: whether a declared block can work on this machine.
- `core/sources/src/install.rs`, `setup.rs`, `toggle.rs`: writing a declaration into place, filling its `[[setup]]` values, turning it off.
- `core/sources/src/detail.rs`: the JSON blocks a `preview` may print.

### `core/markdown`

- `core/markdown/src/lib.rs`: markdown blocks for the preview pane and connector previews. Not CommonMark; unrecognised syntax stays literal.

### `core/storage`

- `core/storage/src/lib.rs`:
  - schema/migrations,
  - candidate upsert/load APIs,
  - usage event persistence,
  - index state persistence.

## Common change recipes

### Tune ranking quality

1. Start in `core/engine/src/config.rs` for weights/hints.
2. Adjust scoring in `core/engine/src/scoring.rs` only if config knobs are insufficient.
3. Keep heuristics centralized; avoid ad-hoc constants in unrelated files.

### Change indexing scope

1. Update defaults and limits in `core/engine/src/config.rs`.
2. Update source-specific logic in `core/engine/src/index/apps.rs`, `core/engine/src/index/files.rs`, or `core/engine/src/index/settings.rs`.
3. Verify behavior with a realistic local config.

### Change persistence behavior

1. Update schema/API behavior in `core/storage/src/lib.rs`.
2. Keep migration compatibility explicit.
3. Re-check bootstrap and cache refresh flow in `core/engine/src/lib.rs`.

## Runtime config keys (backend-relevant)

Runtime file: `config` in the [data directory](../README.md#data) (or `TALARIA_CONFIG_PATH`).

- `app_scan_roots`, `app_scan_depth`, `app_exclude_paths`, `app_exclude_names`
- `file_scan_roots`, `file_scan_extra_roots`, `file_scan_depth` (default: 4, range: 1-12), `file_scan_limit` (default: 8000, range: 500-50000), `file_exclude_paths`
- `skip_dir_names`
- `lazy_indexing_enabled` (default: true) - when true, launcher-open refresh runs only when the index is dirty
- `backend_log_level`
- `launch_at_login`
- `add_to_path` (Windows only, no default) - registers the install directory in `HKCU\Environment` PATH so `talaria <mode>` runs from a terminal. Synced on every launch, so an update that lands elsewhere re-registers. An absent key leaves PATH untouched.

Behavior:

- one `key=value` per line,
- `#` comments supported,
- unknown keys ignored,
- invalid values fall back to defaults.

## Verification

Run the checks in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Reliability rules

- keep tunables in config, not scattered literals,
- keep indexing logic inside `index/*`,
- propagate actionable errors across boundaries,
- prefer predictable bounded work in query-time paths.
