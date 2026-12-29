# Talaria gpui shell

The Windows frontend is drawn by gpui-ce. The launcher backend is
`../backend` (`linows-backend`).

## Running

From the repository root in an x64 Developer Command Prompt:

```cmd
cargo run --locked --manifest-path apps/linows/Cargo.toml
cargo run --locked --manifest-path apps/linows/Cargo.toml -- --hidden
```

`talaria --toggle` and `talaria reload-config` talk to the running
instance over its local control endpoint. See the
[developer guide](../../../DEVELOPMENT.md) for dev builds.
`talaria --explain "<query>"` shows the first 10 indexed results and their score
parts for plain launcher search. It reads the saved index and exits.

## Measuring

Use a different `TALARIA_CONTROL_PORT` to run a separate measurement
instance. `LOOK_PACE_PROBE=1` logs frame and search timings and skips
global hotkey registration. Its default data directory is
`%LOCALAPPDATA%\Talaria\measurement`. Set `TALARIA_DATA_DIR` to a new
directory for each disposable run. `LOOK_MOTION_SCALE=8` slows motion.

The workspace pins a gpui-ce wgpu patch for per-device pipeline caching.
See the note in [the workspace manifest](../Cargo.toml).
