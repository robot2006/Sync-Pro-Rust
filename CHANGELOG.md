# Changelog

All notable changes to Sync Pro are documented here.

## [3.2.0] — 2026-12-24

First public GitHub release of the Rust port.

### Added

- Native Windows desktop application built with Rust and `egui`/`eframe`.
- **Compare** mode: read-only report of missing, extra, differing and renamed files and folders.
- **Mirror Sync** mode: one-way mirror with copy, update, rename and delete actions.
- **Duplicate finder** mode: size + BLAKE2b-256 grouping, manual and automatic cleanup to the Recycle Bin.
- Rename detection using full-content hashes.
- Strict full-hash comparison mode.
- Recursive and top-level-only scanning; hidden/system files and symlinked directories are skipped.
- Parallel hashing via `rayon`.
- Live byte-level progress with speed and ETA for large hashes and copies.
- Atomic, metadata-preserving file copy with size verification and readonly handling.
- Searchable result list, select all/none, open in Explorer, log export and CSV export.
- Bilingual Hungarian/English UI with persistent language setting and optional portable config.
- Crash/panic logging to `error_log.txt`.
- Embedded Orbitron, Inter and Chivo Mono fonts with a custom dark cyborg theme.
- Automated tests, GitHub Actions CI and release workflow.
