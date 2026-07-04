## What does this PR do?

<!-- One or two sentences. Link the issue it closes, if any. -->

## How was it verified?

<!-- Per CONTRIBUTING.md, describe how you MANUALLY verified the end-to-end
     flow (hotkey → generate → proof → insert) on your OS, in addition to
     automated tests. Include your OS and the provider(s) you exercised. -->

## Checklist

- [ ] I ran the checks locally: `npx tsc --noEmit`, `npm run lint`, `npm test`,
      `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`
      (manifest path `src-tauri/Cargo.toml` for the cargo ones).
- [ ] Behavior changes have tests where the code is testable (proof engines
      always are).
- [ ] I manually verified the end-to-end flow on my OS and described it above.
- [ ] **Proof honesty:** nothing in this PR fakes, mocks, or weakens a proof.
      `prove()` still actually runs the artifact; anything unprovable returns
      `Proof::unverified` with a truthful reason; no LLM output is executed in
      a shell. (If your PR touches a provider, say how the proof still holds.)
- [ ] No secrets (API keys, tokens) appear in code, tests, logs, or this PR.
- [ ] Docs updated if behavior or setup changed (README / docs/ / CHANGELOG).
