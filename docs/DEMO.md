# Recording the hero demo GIF

The README embeds `docs/assets/demo.gif`. This is the exact script for
recording it. The GIF's job is to show the *soul* of the app in ~25 seconds:
proof running in front of you, honesty when it can't, and the result landing
at your cursor.

## Target

- File: `docs/assets/demo.gif`
- Size: **under 5 MB** (GitHub renders it inline; keep the repo light)
- Dimensions: ~1000×650 recording area, exported at 700px wide is fine
- Length: ~25–30 s total across the three core scenes (~35 s with the
  optional SQL scene)
- Frame rate: 10–15 fps is plenty for UI

## Tools (Windows)

- [ScreenToGif](https://www.screentogif.com/) — recommended: record a region,
  trim frames, reduce fps, and export GIF with quantization in one tool.
- [LICEcap](https://www.cockos.com/licecap/) — simpler alternative.
- To hit the size budget: 10 fps, crop tight, cut dead frames between scenes,
  and use ScreenToGif's "reduce frame count" on the streaming section.

## Prep

1. Clean desktop, light theme, 100% scaling.
2. VS Code open with a file that plausibly wants a cron line (e.g. a
   `deploy.yml` or a crontab), cursor placed where the expression should land.
3. Attest running with a working API key (Groq is fastest — less dead air).
4. Timezone set so fire times read nicely.
5. Do a dry run — the recording should look like the first take of someone
   who has used the app before, not a fumble.

## Scene 1 — the proof (≈12 s)

1. Click into the VS Code file at the target cursor position.
2. Press **Ctrl+Shift+A**. Popup appears at the cursor.
3. Type: `every weekday at 6pm` and press **Enter**.
4. Let the stream render, then hold ~2 s on the green **✓ Proven** panel so
   the next-5 fire times (with the "in 2d 3h" hints) are readable.
5. Press **Enter** to accept. The popup hides and `0 18 * * 1-5` is typed
   into VS Code at the original cursor. Hold ~1.5 s on the landed text.

## Scene 2 — the honesty moment (≈7 s)

1. Press **Ctrl+Shift+A** again.
2. Type: `cron: at 9am on February 30th` and press **Enter**.
3. Hold ~2.5 s on the amber **⚠ Unverified** panel and its reason. This scene
   is the differentiator — do not cut it short.
4. Press **Esc** to dismiss.

> **Why this exact prompt:** `0 9 30 2 *` is a cron expression that *parses*
> but can never fire (February 30th doesn't exist), so the proof engine
> deterministically finds zero fire times and the panel is **guaranteed**
> amber on every take. Interval-style asks ("every 90 minutes …") are flaky
> on camera — the model may reinterpret them into something that fires, and
> then there is no honesty moment to film.

## Scene 3 — an executed jq program (≈8 s)

1. Press **Ctrl+Shift+A**.
2. Type: `jq: get the names from {"users":[{"name":"ada"},{"name":"lin"}]}`
   and press **Enter**.
3. Hold ~2.5 s on the proof panel showing the program **actually executed**
   and its real output (`"ada"`, `"lin"`).
4. Press **Esc** (no need to insert this one).

## Optional scene 4 — SQL, executed for real (≈8 s)

Only if the size budget allows. It's the strongest "we actually run it" beat:

1. Press **Ctrl+Shift+A**.
2. Type: `sql: top 2 products by revenue from products(name, price, units_sold)`
   and press **Enter**.
3. Hold ~2.5 s on the proof panel: the statement ran on a real in-memory
   SQLite database and the panel shows the actual result rows, not a claim.
4. Press **Esc**.

## Export checklist

- [ ] Under 5 MB
- [ ] Scenes 1–3 present (scene 4 only if the budget allows); the Unverified
      scene is clearly readable
- [ ] No API key, email, or personal paths visible anywhere in frame
- [ ] Saved as `docs/assets/demo.gif`
- [ ] Remove the `<!-- TODO -->` comment above the image in `README.md`
