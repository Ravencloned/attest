import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import Popup from "./Popup";
import type { GenerationResult, KeyStatus } from "../types";

const KEY_OK: KeyStatus = { present: true, keychainError: null };

const RESULT: GenerationResult = {
  providerId: "cron",
  artifact: {
    providerId: "cron",
    content: "0 18 * * 1-5",
    explanation: "Every weekday at 6:00 PM.",
    extra: {},
  },
  proof: {
    verified: true,
    kind: "cron-next-runs",
    summary: "Parsed by croner; next fire times computed.",
    lines: [
      { ok: true, label: "Mon 2026-07-06 18:00", detail: "Asia/Kolkata" },
      { ok: true, label: "Tue 2026-07-07 18:00", detail: null },
    ],
    error: null,
  },
  raw: null,
};

/** Route IPC commands to per-test handlers; unknown commands resolve undefined. */
function setupIPC(handlers: Record<string, (args?: unknown) => unknown>) {
  mockIPC(
    (cmd, args) => {
      const h = handlers[cmd];
      return h ? h(args) : undefined;
    },
    { shouldMockEvents: true }
  );
}

function typeAndSubmit(text: string) {
  const box = screen.getByLabelText("Describe the artifact to generate");
  fireEvent.change(box, { target: { value: text } });
  fireEvent.keyDown(box, { key: "Enter" });
  return box as HTMLTextAreaElement;
}

afterEach(async () => {
  cleanup();
  // The popup's unmount cleanup unlistens asynchronously; let that settle
  // while the IPC mocks are still installed.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("Popup", () => {
  it("renders artifact and proof lines after a successful generate", async () => {
    setupIPC({
      key_status: () => KEY_OK,
      generate: () => RESULT,
    });
    render(<Popup />);

    typeAndSubmit("every weekday at 6pm");

    expect(await screen.findByText("0 18 * * 1-5")).toBeInTheDocument();
    expect(screen.getByText("Proven")).toBeInTheDocument();
    expect(screen.getByText("Mon 2026-07-06 18:00")).toBeInTheDocument();
    expect(screen.getByText("Tue 2026-07-07 18:00")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /accept & insert/i })
    ).toBeEnabled();
    expect(screen.getByRole("button", { name: "Copy" })).toBeInTheDocument();
  });

  it("offers Open Settings when the key is rejected", async () => {
    setupIPC({
      key_status: () => KEY_OK,
      generate: () => {
        throw {
          code: "bad_api_key",
          message: "The API key was rejected by the provider.",
        };
      },
    });
    render(<Popup />);

    typeAndSubmit("every weekday at 6pm");

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("The API key was rejected");
    expect(
      screen.getByRole("button", { name: "Open Settings" })
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("offers Retry for a network error", async () => {
    setupIPC({
      key_status: () => KEY_OK,
      generate: () => {
        throw { code: "network", message: "Network error." };
      },
    });
    render(<Popup />);

    typeAndSubmit("every weekday at 6pm");

    await screen.findByRole("alert");
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
  });

  it("shows prefix chips on an ambiguous error and prepends on click", async () => {
    setupIPC({
      key_status: () => KEY_OK,
      generate: () => {
        throw {
          code: "ambiguous",
          message: "Couldn't tell what kind of artifact you want.",
        };
      },
    });
    render(<Popup />);

    const box = typeAndSubmit("do something every day");

    await screen.findByRole("alert");
    expect(screen.getByRole("button", { name: "regex:" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "jq:" })).toBeInTheDocument();
    // The chips derive from provider metadata, so the new providers appear
    // without any hardcoded frontend list.
    expect(screen.getByRole("button", { name: "sql:" })).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "datefmt:" })
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "cron:" }));
    expect(box.value).toBe("cron: do something every day");
  });

  it("shows the metadata hint badge for sql and datefmt prefixes", async () => {
    setupIPC({ key_status: () => KEY_OK });
    render(<Popup />);

    const box = screen.getByLabelText("Describe the artifact to generate");
    fireEvent.change(box, { target: { value: "sql: top 3 customers" } });
    // findBy: lets the mount-time surface/key-status promises settle in act.
    expect(await screen.findByText("SQL query")).toBeInTheDocument();

    // Alias prefixes resolve to the canonical provider's hint.
    fireEvent.change(box, { target: { value: "date: iso 8601 please" } });
    expect(screen.getByText("date format string")).toBeInTheDocument();

    fireEvent.change(box, { target: { value: "9:30 every day" } });
    expect(screen.queryByText("SQL query")).toBeNull();
    expect(screen.queryByText("date format string")).toBeNull();
  });

  it("refuses to copy artifact text containing control characters", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    // The Rust core rejects control chars at Accept; if a bug ever let one
    // through, the frontend copy path must still refuse it.
    const sneaky: GenerationResult = {
      ...RESULT,
      artifact: {
        ...RESULT.artifact,
        content: "0 18 * * 1-5" + String.fromCharCode(0x1b) + "[31m",
      },
    };
    setupIPC({
      key_status: () => KEY_OK,
      generate: () => sneaky,
    });
    render(<Popup />);

    typeAndSubmit("every weekday at 6pm");
    fireEvent.click(await screen.findByRole("button", { name: "Copy" }));

    expect(
      await screen.findByRole("button", { name: "Blocked: unsafe text" })
    ).toBeInTheDocument();
    expect(writeText).not.toHaveBeenCalled();
  });

  it("fills the input from an empty-state example chip", async () => {
    setupIPC({ key_status: () => KEY_OK });
    render(<Popup />);

    const chip = await screen.findByRole("button", {
      name: "regex for emails on my domain",
    });
    fireEvent.click(chip);

    const box = screen.getByLabelText(
      "Describe the artifact to generate"
    ) as HTMLTextAreaElement;
    expect(box.value).toBe("regex for emails on my domain");
  });

  it("invalidates a shown result when the input is edited, so Enter regenerates instead of accepting stale output", async () => {
    const generated: string[] = [];
    let inserts = 0;
    setupIPC({
      key_status: () => KEY_OK,
      generate: (args) => {
        generated.push((args as { input: string }).input);
        return RESULT;
      },
      accept_and_insert: () => {
        inserts++;
        return { method: "typed", restoredClipboard: false, message: "ok" };
      },
    });
    render(<Popup />);

    const box = typeAndSubmit("every weekday at 6pm");
    expect(await screen.findByText("0 18 * * 1-5")).toBeInTheDocument();

    // Editing the input must drop the stale result immediately…
    fireEvent.change(box, { target: { value: "every weekday at 7pm" } });
    expect(screen.queryByText("0 18 * * 1-5")).toBeNull();

    // …and Enter must start a fresh generation, never accept the old artifact.
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByText("0 18 * * 1-5")).toBeInTheDocument();
    expect(inserts).toBe(0);
    expect(generated).toEqual(["every weekday at 6pm", "every weekday at 7pm"]);
  });

  it("seeds generation ids from the wall clock so a webview reload never reuses old ids", async () => {
    const before = Date.now();
    const ids: number[] = [];
    setupIPC({
      key_status: () => KEY_OK,
      generate: (args) => {
        ids.push((args as { genId: number }).genId);
        return RESULT;
      },
    });
    render(<Popup />);

    typeAndSubmit("every weekday at 6pm");
    await screen.findByText("0 18 * * 1-5");

    // The backend GenTracker is monotonic for the app's lifetime; a reloaded
    // webview must issue ids above anything a previous session could have sent.
    expect(ids).toHaveLength(1);
    expect(ids[0]).toBeGreaterThan(before);
    expect(Number.isSafeInteger(ids[0])).toBe(true);
  });

  it("prompts for a key when none is configured, with a keychain-specific message", async () => {
    setupIPC({
      key_status: (): KeyStatus => ({
        present: false,
        keychainError: "OS keychain locked",
      }),
    });
    render(<Popup />);

    expect(
      await screen.findByText("Keychain unavailable: OS keychain locked")
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Open Settings" })
    ).toBeInTheDocument();
  });

  // MUST run last in this file: a successful providers_meta load is cached
  // for the module's lifetime, and every earlier test relies on the static
  // fallback (their IPC mock resolves providers_meta to undefined).
  it("swaps chips and badge to the registry payload once providers_meta resolves", async () => {
    setupIPC({
      key_status: () => KEY_OK,
      providers_meta: () => [
        {
          id: "sql",
          aliases: ["q"],
          hint: "registry SQL hint",
          example: "sql: straight from the registry",
        },
      ],
    });
    render(<Popup />);

    // Idle example chips re-render from the registry payload…
    expect(
      await screen.findByRole("button", {
        name: "sql: straight from the registry",
      })
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "regex for emails on my domain" })
    ).toBeNull();

    // …and a registry-declared alias drives the badge hint.
    const box = screen.getByLabelText("Describe the artifact to generate");
    fireEvent.change(box, { target: { value: "q: top customers" } });
    expect(screen.getByText("registry SQL hint")).toBeInTheDocument();
  });
});
