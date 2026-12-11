<!-- Any language is fine. Short and honest is best. -->

## What and why

## Checks

- [ ] `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` and the tests (`cargo nextest run --workspace` and `cargo test --workspace --doc`, or `cargo test --workspace`) pass
- [ ] `cargo xtask check-deps` and `cargo xtask hygiene` pass
- [ ] Window changes: the smoke test passes (`client/scripts/smoke.ps1`)
- [ ] New dependency: its license is named below and `cargo deny` passes
- [ ] No absolute paths, user names or private e-mails in code, texts or commits
- [ ] Texts for people have no long dashes, and window strings go through `qsTrId` with English and Russian

## AI use

- [ ] No AI assistant was used
- [ ] An AI assistant helped, and I have read, understood and tested every line. What it did, in a few words:

## Not checked

<!-- What you could not test, for example "not run on Linux". -->

## License

By submitting this I agree that my contribution is licensed under `MIT OR Apache-2.0`, as described in CONTRIBUTING.md.
