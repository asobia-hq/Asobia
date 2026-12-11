# Contributing to Asobia

Thank you for looking. Asobia is pre-release, so ideas, bug reports and "I lost my save in game X" stories help as much as code.

## Talking to us

- **Any language is fine** for issues, pull requests and discussion. Write in the language you are most comfortable with. If something is hard to follow, we will ask, or use a translator.
- Security problems: please do not open a public issue. See [SECURITY.md](SECURITY.md).
- Big changes (a new store, a new file format, anything that touches how saves are stored): open an issue first so we can agree on the shape before you spend time.

## What we will not accept

These come from the project's principles and do not change from pull request to pull request.

- **No piracy.** No built-in sources of pirated games, no lists of them, no links, no "how to connect" guides, in the core or in the official repositories. Asobia is a legal core with a plugin interface, in the spirit of Kodi and VLC.
- **No tampering with other clients.** We do not patch Steam or other stores' clients, and we do not bypass DRM or anti-cheat. Anything that edits another program's files needs an issue first, and the answer is usually no.
- **No telemetry, ads or accounts** on our side, and nothing that needs a server we run.
- **No copy-left code in the core.** Do not copy GPL, AGPL or LGPL code into the core crates. Permissive code (MIT, BSD, Apache-2.0, ISC, Zlib, Unlicense) is fine with its notice kept. GPL programs may be run as separate programs, not embedded.
- **No new dependency without a license check** (see below).

## Building and testing

You need Rust. The exact toolchain is pinned in `rust-toolchain.toml`, and `rustup` picks it up by itself.

The core (all crates except the window):

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
cargo test --workspace --locked --doc
cargo xtask check-deps
cargo xtask hygiene
```

- The tests run in [cargo-nextest](https://nexte.st) (`cargo install cargo-nextest --locked`, or a ready-made binary from its site): it runs the tests of all crates side by side and takes about two thirds of the time of `cargo test`. It does not run the examples in doc comments, so the `--doc` line is needed too. Without nextest, `cargo test --workspace --locked` runs everything, and CI does that.
- While you work on one crate, test only it: `cargo nextest run -p asobia-core`.
- nextest runs every test in its own process, several at a time. A name that must be unique on the computer (a pipe, a file outside the test's own temporary folder) needs the process id in it, a counter alone is not enough.
- Low on memory, or a game is running: add `--build-jobs 4` (`-j 4` for `cargo test` and `cargo build`).
- Some tests measure real time. On a very busy computer, or started with a lowered priority, a few of them can fail: run those alone (`cargo nextest run <name>`) before looking for a bug.
- Dev builds keep only files and lines for backtraces, not variables. For a debugger: `cargo build --config profile.dev.debug=true`.
- `cargo xtask check-deps` checks which crate may depend on which. A new crate needs a rule in `xtask/src/deps.rs`.
- `cargo xtask hygiene` checks what must never reach the repository: absolute paths, long dashes in Markdown, forbidden words, the identity and the time zone of commits. Run it before every commit.
- Licenses of dependencies are checked by `cargo deny` (config in `deny.toml`), and CI runs it.
- OS-specific code lives only in `asobia-platform`, behind `#[cfg(windows)]` where it is Windows-only. Tests should make sense on Linux too. CI runs the tests on Windows and Linux. On Windows you can try Linux in WSL: clone the repository there and run the same commands.

The window (Qt 6 Quick, in `client/`) needs Windows, the MSVC build tools and Qt 6.12. Details are in `client/README.md`. In short, in PowerShell:

```text
cd client
. .\scripts\env.ps1        # sets Qt for this session only, nothing is saved
cargo build --release
.\scripts\smoke.ps1        # headless check against a fake daemon, exit code 0 means passed
.\scripts\try.ps1          # the real window with the real daemon and your Steam library
```

The smoke test uses a fake daemon with made-up games and never starts Steam or a game. `env.ps1` finds Qt through `ASOBIA_QT_DIR`, or in the folder named by `ASOBIA_LAB`. Builds are large, so point `CARGO_TARGET_DIR` at a roomy disk.

Please keep tests away from real data: a test never starts a game or Steam.

## Code rules

Short version: code should be easy for the next human (or AI) to read. Comments say **why**, not what.

**Rust**

- No `unwrap` or `expect` outside tests and start-up. Errors are typed, and the outside world gets error codes.
- Operating system code only in `asobia-platform`. HTTP only in the network module. Store providers reach the outside world only through the host interface they are given.
- `asobia-core` does not depend on providers, the database or the platform.
- No absolute paths or user names in code, tests, logs or messages.
- Lints are errors. If one must be silenced, use `#[expect(lint, reason = "why")]`, never a bare `#[allow]`. `#[ignore]` on a test needs a comment saying why. "Fixed it by turning the check off" is not a fix.
- The save engine (`asobia-saves`) is strict: write the invariant and its test first, then the code. No temporary bypasses of checks. Read `docs/spec/saves-invariants.md` before changing it.
- A new dependency needs a named license and a pass of `cargo deny`.

**QML (the window)**

- Qt 6 syntax only: `import QtQuick` without a version, `MultiEffect`, `Connections` with `function onX()`.
- Only the building blocks in `client/kit` and the Qt modules already in use. No Qt Quick Controls, and no Qt module that is GPL-only (Qt is used under the LGPL, dynamically). If unsure, ask.
- Colors, radii, durations and font sizes come from `Theme` tokens, never literals.
- Motion goes through `Spring` from `kit`, not `Behavior` or `NumberAnimation`.
- Every visible string goes through `qsTrId`, with English and Russian in `client/i18n/*.ts`.
- Every interactive element has a role, a name for screen readers and a way to reach it with the keyboard.
- Words in the window are plain and friendly: "saves", not "snapshots"; "return", not "rollback". Asobia says "I" about itself and talks to the player as "you".

**Texts for people** (README, docs, window strings): no long dashes, use a plain "-". Keep sentences short.

## Commits and pull requests

- One idea per commit. Style is conventional and plain English: `feat(daemon): ...`, `fix(client): ...`, `docs: ...`, `test(saves): ...`. Say what changes for the user or the code.
- Commit with a name and an address you are happy to see published, such as a GitHub noreply address. `cargo xtask hygiene` checks the commit identity.
- Keep a pull request small enough to review in one sitting.
- Before opening a pull request: format, clippy, tests, `check-deps` and `hygiene` pass (the template reminds you). For window changes, run the smoke test.
- Be honest about what is **not** tested. "Not tested on Linux" is a fine thing to write.

## Using AI assistants

Asobia is built with AI coding assistants, openly (see the README). You may use them too. The rules are the same for everyone:

- **A human is responsible.** Whoever opens the pull request has read every line, understands it and can explain it. "The assistant wrote it" is not an answer in review. Code pasted without being understood will be sent back.
- **Say so in the pull request.** Tick the AI box in the template and write briefly what the assistant did (for example "drafted the tests" or "wrote most of the module"). You do not need to name the product. We ask because it tells the reviewer where to look harder, not to judge you.
- **Same bar for everything.** AI-written code passes the same tests, lints and review as hand-written code. Save-engine code gets extra care either way.
- **No private material.** Do not paste secrets, other people's private data or code you may not share into an assistant, and do not submit output that copies code under an incompatible license.
- **Commit messages carry no AI attribution lines.** The disclosure belongs in the README and in the pull request, not in every commit.
- **Issues and comments** may be machine-translated or machine-assisted. That is fine, just keep them true.

## Licensing of contributions

Asobia is licensed under `MIT OR Apache-2.0`. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Asobia, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

Plugins that you publish yourself may use any open-source license. The official plugin repository accepts any OSI-approved license with public source code and a `license` field in SPDX form, and does not accept closed-source plugins. Plugins under copy-left licenses run as separate processes.

## Translations

The window speaks English and Russian today, and more languages are planned. A machine translation is only a draft, so a read-through by a native speaker is very welcome. Open an issue and say which language.
