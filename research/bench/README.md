# Talaria research benches (not shipped)

Standalone crate, outside the workspace. Measures ideas from the look-and-speed research.
Runs on Linux; Windows numbers need a rerun on a Windows box.

    cargo run --release --bin matcher      # current fuzzy DP vs memchr prefilter vs nucleo
    cargo run --release --bin walk -- /usr # serial+fs::metadata vs entry metadata vs parallel walk
    cargo run --release --bin sqlite_open  # SqliteStore::open per keystroke vs a kept connection

`src/look_matching.rs` is a copy of `core/matching/src/lib.rs` at the time of writing.
