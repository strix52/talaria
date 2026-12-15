# Talaria architecture

Talaria is a Rust launcher for Windows. The gpui shell calls the
backend in the same process. The backend coordinates the engine, storage,
and platform adapters.

```mermaid
flowchart LR
    Input[Keyboard and global hotkey] --> UI[gpui launcher]
    UI --> Backend[linows backend]
    Backend --> Engine[QueryEngine]
    Backend --> Platform[Windows adapters]
    Engine --> Store[SQLite storage]
    Engine --> Sources[User sources and connectors]
```

## Modules

| Path | Responsibility |
| --- | --- |
| `apps/linows/gpui` | Window, shortcuts, launcher, settings, and commands |
| `apps/linows/backend` | Search workers, index watchers, OS integration, and config writes |
| `core/engine` | Query parsing, indexing, scoring, source orchestration, and usage feedback |
| `core/indexing`, `core/matching`, `core/ranking` | Candidate records, matching, and ranking primitives |
| `core/storage` | SQLite schema, candidate persistence, usage, and index state |
| `core/sources` | Source declarations, row formats, connector protocol, and script commands |
| `core/tools` | Preferred editor, terminal, and file-manager command composition |
| `core/calc`, `core/netspeed`, `core/markdown` | Calculator, speed test, and preview rendering data |

## Search and indexing

The backend bootstraps the index from applications, files, system settings,
and user sources. Watchers schedule updates when supported inputs change.
The in-memory engine searches the current candidate set while indexing runs.

The engine parses scope prefixes, normalizes text, and scores title and path
matches. It adjusts scores using usage and recency. Opening an item records
the action in SQLite and updates in-memory ranking. Query-specific history
helps later searches for the same item.

## Sources and configuration

The data directory contains `config` and
`talaria.db`. It also contains `sources/`, `connectors/`, and caches. See the
[platform paths](../README.md#data).

The engine reads source declarations and manages connectors. The backend
runs source commands and passes their rows back to the engine. Cached rows
preserve the last successful output when a refresh fails.

See the [backend guide](backend-guide.md), [user sources guide](user-sources.md),
and [connector protocol](integrating.md).
