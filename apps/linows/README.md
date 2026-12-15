# Talaria desktop app

The desktop app runs on Windows. The executable is `talaria`.

| Directory | Role |
| --- | --- |
| `gpui/` | Window, launcher, settings, and keyboard bindings |
| `backend/` | Search, indexing, configuration, and OS integration |
| `../../core/` | Shared Rust crates for search, ranking, and storage |

The Windows host uses a loopback TCP control endpoint. Use
`talaria --toggle` to summon the launcher and `talaria reload-config` to
reload settings.

See [build instructions](BUILDING.md) and the [architecture guide](../../docs/architecture.md).
