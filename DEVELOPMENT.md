# Developing Talaria

Talaria is a Windows desktop launcher. The gpui shell and its backend live in
`apps/linows`; the Rust engine and reusable crates live in `core`. The two
workspaces keep separate lockfiles.

## Build and run

Install stable Rust, the Visual Studio C++ Build Tools, and a Windows SDK.
From an x64 Developer Command Prompt at the repository root:

```cmd
cargo run --locked --manifest-path apps/linows/Cargo.toml
cargo run --locked --release --manifest-path apps/linows/Cargo.toml
```

From a regular prompt, prefix the command with
`scripts\windows\with-vcvars.bat`. The root Makefile also provides
`make app-run` and `make app-run-release`.

A debug build keeps its data in the `dev` subdirectory of the
[Talaria data directory](README.md#data). Existing `config.dev` and
`talaria.dev.db` files at the old location still work. Set `TALARIA_DATA_DIR`
to choose a disposable directory. Quit a running release before testing the
launcher hotkey. For the local control endpoint and isolated
measurement runs, see the [gpui developer notes](apps/linows/gpui/README.md).

## Verify changes

Follow [CONTRIBUTING.md](CONTRIBUTING.md) for both workspaces. Run
`bash scripts/check-core-deps.sh` from Git Bash as well. GitHub Actions
runs the application and core checks on Windows.

## Package a release

See [Building Talaria](apps/linows/BUILDING.md) for the NSIS installer and
the Windows release workflow.
