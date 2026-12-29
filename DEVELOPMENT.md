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

## Search benchmark

`core/engine/examples/search_bench.rs` builds a deterministic synthetic index
(~31,000 rows: 30,000 files, 800 folders, 150 apps, 60 settings) and times
engine construction plus common search queries. Run it in release mode:

```cmd
cargo run --locked --release --manifest-path core/Cargo.toml -p look-engine --example search_bench -- --json bench-head.json
```

To compare base and head JSON outputs locally (the same script CI uses):

```cmd
python scripts/compare-search-bench.py --base bench-base.json --head bench-head.json
```

Pass multiple `--base` and `--head` files from alternating runs to reduce
measurement noise. The script exits non-zero only on a repeated regression
(median >= 1.50x slower and >= 500 us slower, repeated across alternating pairs).

## Package a release

See [Building Talaria](apps/linows/BUILDING.md) for the NSIS installer and
the Windows release workflow.
