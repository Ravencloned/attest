# Roadmap

Attest grows one proof at a time. A feature ships when its proof is real —
never before. This file is direction, not a promise of dates.

## Shipped

### Phase 1 — cron (v0.1.0)
- Global hotkey → popup at cursor → plain English → cron expression.
- Proof: the next 5 fire times, computed in the user's timezone by the real
  `croner` engine. Unprovable results shown as **Unverified**, never faked.
- Insert at the originally-focused cursor with clipboard save/restore.

### Phase 2 — regex + jq (v0.2.0)
- **regex** provider (`regex:` / `re:`): the pattern is compiled with
  `fancy-regex` and actually run against positive and negative test cases;
  every case's pass/fail is shown.
- **jq** provider (`jq:`): the program is actually executed against the
  sample JSON by an embedded jq engine (`jaq`); the real output is shown.
- Honest routing: below the confidence floor Attest asks you to prefix
  instead of guessing.
- Hardening: single-line insertion sanitization, atomic settings writes,
  timezone validation, generation-cancel race fixes, file logging, clearer
  key status, self-hosted (Tailscale/localhost) endpoints.

## Next

- **git provider** — plain English → a git command, proven by a dry-run or
  an explain step (e.g. `--dry-run`, `rev-parse`-level checks) that shows
  what the command *would* do before you accept it. Never executed for real
  as part of the proof; the honesty bar from
  [docs/adding-a-provider.md](docs/adding-a-provider.md) applies in full.
- **macOS focus capture** — AX-based capture/restore of the originally
  focused element, so macOS insertion matches the Windows tier-1 behaviour.
- **Wayland story** — global shortcuts and synthetic input are restricted by
  design on Wayland; investigate the portal APIs (`GlobalShortcuts`,
  `RemoteDesktop`) and document what is and isn't possible.
- **Auto-updater** — Tauri updater wiring so releases install themselves.
- **Signed binaries** — code signing for Windows and macOS to remove the
  SmartScreen/Gatekeeper friction.
- **Provider SDK docs** — grow [docs/adding-a-provider.md](docs/adding-a-provider.md)
  into a fuller SDK reference as the trait surface stabilises.

## Want to add a provider?

Providers are the most valuable contribution and are deliberately cheap to
write: one file plus one registry line. SQL, `tar`/`ffmpeg` flags, `chmod`
octals, systemd timers, crontab-with-comments — anything whose correctness
can be *actually demonstrated* in-process is fair game. Start with
[docs/adding-a-provider.md](docs/adding-a-provider.md) and open an issue to
discuss the proof design before writing code; the proof is the hard part and
the fun part.
