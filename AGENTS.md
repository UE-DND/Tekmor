# Ochetos

Ochetos builds and flashes STM32 firmware and monitors serial ports on Apple Silicon (macOS 15+) and Windows (x64 and native ARM64, Windows 10 1903+ / 11) using Rust 1.100.0 (edition 2024) and GPUI. `Workspace` owns GPUI entity state and task lifecycles on the UI thread in `ochetos-app`. `ochetos-core` coordinates build, flash and reset through `STM32Workflow`. Run external tool commands through `CommandRunner` for cancellation and timeouts. `ochetos-workbench` owns console buffering and search, build diagnostic locations and workbench layout.

## Project and hardware contracts

- Validate the in-memory configuration with `ProjectConfiguration::validate()`. Persist preferences atomically through `PreferencesStore` in app-local `settings.json` (schema version `1`).
- Keep Ochetos configuration outside imported projects and treat their CMake files and presets as read-only. Build in Ochetos's cache. When cleaning a project, remove only its own cache directories.
- In the app, identify the target and require confirmation before flashing dropped or standalone firmware or erasing internal flash. Raw BIN files require an explicit 32-bit load address.
- During pre-release, keep internal databases, data structures and wire formats at version `1`. Edit the current schema directly without migrations, legacy branches or compatibility aliases.

## Platform scope

- Support ONLY macOS (`aarch64-apple-darwin`) and Windows (`x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`). Omit Linux code paths.
- Keep `ochetos-workbench` pure Rust with zero platform I/O dependencies. Isolate OS-specific APIs in `ochetos-core` behind `#[cfg(target_os = "macos")]` and `#[cfg(target_os = "windows")]`.

## Rust and localization

- Document public APIs with `///`. Prefer pattern matching and checked conversions. Document any non-obvious safety invariant for a necessary `unwrap()`, `expect()` or `unsafe` block. Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/).
- Use `gpui-kit` (`gpui-component` + `gpui-kit-assets`) while preserving Ochetos's restrained engineering style: neutral flat surfaces, 1px hairlines, 5px/8px radii, zero floating card/FAB/capsule clutter.
- Route all user-facing copy through `ochetos_core::l10n` (`assets/locales/{en,zh-Hans}.json`). Keep key sets and placeholders 100% matched across `en` and `zh-Hans`.

## Code discipline and testing

- **Minimal design**: Reuse `ochetos-core` and `ochetos-workbench`; avoid speculative abstractions, `trait`/factory indirection for single-implementation internal types, pass-through wrappers around `CommandRunner`/`STM32Workflow` and unnecessary task/async layers. Delete dead code when refactoring.
- **Boundary-only defense**: Trust Rust types and `ProjectConfiguration::validate()`—omit OS version checks below macOS 15 or Windows 10 1903 and repeated internal config/path re-checks.
- **Fail fast**: Do not use `.ok()` or `.unwrap_or_default()` to silence subprocess, file I/O, serial or config errors into fabricated defaults; always propagate unexpected errors and `OchetosError::Cancelled`.
- **High-value tests**: Test `STM32Workflow` transitions, `CommandRunner` timeout/cancellation, diagnostics, cache boundaries, `HardwareAutoSelection` and real regressions. Skip mirror tests, weak assertions (`.is_some()`), trivial value/wrapper tests and call-count mocks. Never widen access control or add production test hooks; name tests for expected behavior, not old bugs.

## Validation

Run checks from the repository root. For Rust changes, check formatting and run strict Clippy across the workspace.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

Reuse existing temporary project and command fixtures for workflow tests where applicable. Run focused tests during development and `cargo test --workspace` at completion. For changes to the app, resources or build settings, also build `ochetos-app`.

```sh
cargo build -p ochetos-app
```

Docs-only changes may skip tests with a note. After further edits, failures or new evidence, rerun affected checks only. Fix regressions introduced by the change and report unrelated failures or remaining limitations.

## Workflow and Git

- Implement and validate without waiting for plan approval. Decide reversible details independently. Ask only when ambiguity materially affects acceptance or a decision about data loss, external protocol breaks or new dependencies lacks authorization. Continue independent work while waiting. Report authorized breaking changes.
- Commit or push only on explicit request. Give each commit one logical change and a Gitmoji title of the form `<emoji> <concise Chinese summary>`. Gitmoji is optional for PR titles.
- Prefer stacked PRs for dependent, independently reviewable changes. Keep each stack in one repository. Target trunk with the first PR and the preceding branch with each subsequent PR. Open separate PRs against the appropriate trunk for unrelated changes.
