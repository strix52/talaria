# Contributing to Talaria

Issues and pull requests are welcome. Describe the change and how you tested it.

Run these checks from the repository root.

```sh
cargo fmt --all --manifest-path apps/linows/Cargo.toml -- --check
cargo clippy --manifest-path apps/linows/Cargo.toml --locked --workspace --all-targets -- -D warnings
cargo test --manifest-path apps/linows/Cargo.toml --locked --workspace
cargo fmt --all --manifest-path core/Cargo.toml -- --check
cargo clippy --manifest-path core/Cargo.toml --locked --workspace --all-targets -- -D warnings
cargo test --manifest-path core/Cargo.toml --locked --workspace
```

Contributions are licensed under GPL-3.0-or-later. There is no CLA.
