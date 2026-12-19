import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import PairingPanel from "./PairingPanel.svelte";
import type { SetupResult } from "../domain/display";

const pinSet = { ssid: "Home", internet: "none" as const, pinSet: true };

async function enterPin(pin: string) {
  for (const digit of pin)
    await fireEvent.click(screen.getByRole("button", { name: digit }));
}
function show() {
  return screen.getByRole("button", { name: "Show the code" });
}

describe("showing a setup code on the Buddy's screen", () => {
  it("needs a parent's screen PIN before anything else", () => {
    const onCode = vi.fn();
    render(PairingPanel, {
      network: { ...pinSet, pinSet: false },
      onCode,
      onClose: vi.fn(),
    });
    expect(screen.getByText(/needs to set a screen PIN/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "1" })).toBeNull();
    expect(onCode).not.toHaveBeenCalled();
  });

  it("asks for the code the parent chose and then shows it", async () => {
    const onCode = vi
      .fn<(kind: string, pin: string) => Promise<SetupResult>>()
      .mockResolvedValue({
        ok: true,
        url: "blob:qr",
        expiresAt: 1_700_000_000_000,
      });
    const onClose = vi.fn();
    render(PairingPanel, { network: pinSet, onCode, onClose });
    // Four digits at least, as the hub's own PIN rule requires.
    expect(show().hasAttribute("disabled")).toBe(true);
    await enterPin("48");
    expect(show().hasAttribute("disabled")).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await enterPin("291");
    expect(show().hasAttribute("disabled")).toBe(false);
    await fireEvent.click(
      screen.getByRole("button", { name: "Away from home" }),
    );
    await fireEvent.click(show());
    await waitFor(() =>
      expect(
        screen.getByRole("img", { name: "Setup code to scan" }),
      ).toBeTruthy(),
    );
    expect(onCode).toHaveBeenCalledWith("relay", "4291");
    expect(
      screen
        .getByRole("img", { name: "Setup code to scan" })
        .getAttribute("src"),
    ).toBe("blob:qr");
    // The PIN pad is gone with the PIN, and closing says so.
    expect(screen.queryByRole("button", { name: "1" })).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("keeps the home-network code as the default", async () => {
    const onCode = vi
      .fn<(kind: string, pin: string) => Promise<SetupResult>>()
      .mockResolvedValue({ ok: true, url: "blob:qr", expiresAt: 1 });
    render(PairingPanel, { network: pinSet, onCode, onClose: vi.fn() });
    await enterPin("4829");
    await fireEvent.click(show());
    await waitFor(() => expect(onCode).toHaveBeenCalledWith("lan", "4829"));
  });

  it("says what a refusal means and asks for the PIN again", async () => {
    const onCode = vi
      .fn<(kind: string, pin: string) => Promise<SetupResult>>()
      .mockResolvedValueOnce({ ok: false, reason: "pin" })
      .mockResolvedValueOnce({ ok: false, reason: "locked" })
      .mockRejectedValueOnce(new Error("agent lost"));
    render(PairingPanel, { network: pinSet, onCode, onClose: vi.fn() });
    for (const expected of [
      /not right/,
      /few minutes/,
      /Could not show a code/,
    ]) {
      await enterPin("4829");
      await fireEvent.click(show());
      await waitFor(() => expect(screen.getByText(expected)).toBeTruthy());
      // Back at the pad, with nothing left of the PIN that was tried.
      expect(show().hasAttribute("disabled")).toBe(true);
      expect(screen.queryByRole("img")).toBeNull();
    }
    expect(onCode).toHaveBeenCalledTimes(3);
  });

  it("closes without asking for anything", async () => {
    const onClose = vi.fn();
    const onCode = vi.fn();
    render(PairingPanel, { network: pinSet, onCode, onClose });
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onCode).not.toHaveBeenCalled();
  });

  it("waits visibly while the Buddy mints", async () => {
    let release: (result: SetupResult) => void = () => {};
    const onCode = vi.fn(
      () =>
        new Promise<SetupResult>((resolve) => {
          release = resolve;
        }),
    );
    render(PairingPanel, { network: pinSet, onCode, onClose: vi.fn() });
    await enterPin("4829");
    await fireEvent.click(show());
    await waitFor(() => expect(screen.getByText(/Asking Buddy/)).toBeTruthy());
    release({ ok: true, url: "blob:qr", expiresAt: 1 });
    await waitFor(() =>
      expect(
        screen.getByRole("img", { name: "Setup code to scan" }),
      ).toBeTruthy(),
    );
  });

  it("takes at most eight digits, as the hub's PIN rule allows", async () => {
    const onCode = vi
      .fn<(kind: string, pin: string) => Promise<SetupResult>>()
      .mockResolvedValue({ ok: true, url: "blob:qr", expiresAt: 1 });
    render(PairingPanel, { network: pinSet, onCode, onClose: vi.fn() });
    await enterPin("1234567890");
    await fireEvent.click(show());
    await waitFor(() => expect(onCode).toHaveBeenCalledWith("lan", "12345678"));
  });
});
