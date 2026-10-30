import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import WifiPanel from "./WifiPanel.svelte";
import Keyboard from "./Keyboard.svelte";
import type { JoinResult, WifiNetwork } from "../domain/display";

const home: WifiNetwork = {
  ssid: "Home",
  signal: 80,
  secure: true,
  active: true,
};
const cafe: WifiNetwork = {
  ssid: "Cafe",
  signal: 50,
  secure: false,
  active: false,
};
const pinSet = { ssid: "Home", internet: "none" as const, pinSet: true };

async function type(text: string) {
  for (const key of text)
    await fireEvent.click(
      screen.getByRole("button", { name: key === " " ? "Space" : key }),
    );
}
async function enterPin(pin: string) {
  for (const digit of pin)
    await fireEvent.click(screen.getByRole("button", { name: digit }));
}

describe("joining Wi-Fi from the Buddy's screen", () => {
  it("needs a parent's screen PIN before anything else", () => {
    const onScan = vi.fn();
    render(WifiPanel, {
      network: { ...pinSet, pinSet: false },
      onScan,
      onJoin: vi.fn(),
      onClose: vi.fn(),
    });
    expect(
      screen.getByText(/set a screen PIN in the FamBuddy app/),
    ).toBeTruthy();
    expect(onScan).not.toHaveBeenCalled();
  });

  it("picks a locked network, types its password, enters the PIN and joins", async () => {
    const onJoin = vi
      .fn<
        (
          ssid: string,
          password: string | null,
          pin: string,
        ) => Promise<JoinResult>
      >()
      .mockResolvedValueOnce({ ok: false, reason: "pin" })
      .mockResolvedValueOnce({ ok: false, reason: "locked" })
      .mockResolvedValueOnce({ ok: false, reason: "failed" })
      .mockResolvedValueOnce({ ok: true });
    const onClose = vi.fn();
    render(WifiPanel, {
      network: pinSet,
      onScan: vi.fn().mockResolvedValue([home, cafe]),
      onJoin,
      onClose,
    });
    expect(await screen.findByText("Connected to Home.")).toBeTruthy();
    await fireEvent.click(await screen.findByRole("button", { name: /^Home/ }));
    const next = screen.getByRole("button", {
      name: "Next",
    }) as HTMLButtonElement;
    expect(next.disabled).toBe(true);
    await fireEvent.click(screen.getByRole("button", { name: "Shift" }));
    await type("C");
    await type("orrect horse");
    expect(screen.getByLabelText("Password").textContent).toBe("•".repeat(13));
    await fireEvent.click(screen.getByRole("button", { name: "Show" }));
    expect(screen.getByLabelText("Password").textContent).toBe("Correct horse");
    await fireEvent.click(screen.getByRole("button", { name: "Next" }));
    const join = screen.getByRole("button", {
      name: "Join",
    }) as HTMLButtonElement;
    await enterPin("123");
    expect(join.disabled).toBe(true);
    await enterPin("49");
    await fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await fireEvent.click(screen.getByRole("button", { name: "Join" }));
    expect(onJoin).toHaveBeenLastCalledWith("Home", "Correct horse", "1234");
    expect(await screen.findByText("That PIN is not right.")).toBeTruthy();
    await enterPin("0000");
    await fireEvent.click(screen.getByRole("button", { name: "Join" }));
    expect(await screen.findByText(/Too many wrong PINs/)).toBeTruthy();
    await enterPin("1234");
    await fireEvent.click(screen.getByRole("button", { name: "Join" }));
    expect(await screen.findByText(/Could not join Home/)).toBeTruthy();
    expect(screen.getByLabelText("Password")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await enterPin("1234");
    await fireEvent.click(screen.getByRole("button", { name: "Join" }));
    expect(await screen.findByText("Connected to Home.")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(onClose).toHaveBeenCalled();
  });

  it("joins an open network with only the PIN, and steps back", async () => {
    const onJoin = vi.fn().mockRejectedValue(new Error("down"));
    render(WifiPanel, {
      network: { ...pinSet, ssid: "" },
      onScan: vi.fn().mockResolvedValue([cafe]),
      onJoin,
      onClose: vi.fn(),
    });
    expect(screen.getByText("Not connected to Wi-Fi.")).toBeTruthy();
    await fireEvent.click(await screen.findByRole("button", { name: /^Cafe/ }));
    expect(screen.getByLabelText("PIN")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await fireEvent.click(await screen.findByRole("button", { name: /^Cafe/ }));
    await enterPin("123456789");
    expect(screen.getByLabelText("PIN").textContent).toBe("•".repeat(8));
    await fireEvent.click(screen.getByRole("button", { name: "Join" }));
    expect(onJoin).toHaveBeenCalledWith("Cafe", null, "12345678");
    expect(
      await screen.findByText("Wi-Fi is unavailable right now."),
    ).toBeTruthy();
  });

  it("goes back from the PIN to the password, and from the password to the list", async () => {
    render(WifiPanel, {
      network: pinSet,
      onScan: vi.fn().mockResolvedValue([home]),
      onJoin: vi.fn(),
      onClose: vi.fn(),
    });
    await fireEvent.click(await screen.findByRole("button", { name: /^Home/ }));
    await type("password");
    await fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.getByLabelText("Password")).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.getByRole("list", { name: "Nearby networks" })).toBeTruthy();
  });

  it("says when nothing is found or scanning fails, and looks again", async () => {
    const onScan = vi
      .fn()
      .mockResolvedValueOnce([])
      .mockRejectedValueOnce(new Error("no radio"));
    render(WifiPanel, {
      network: pinSet,
      onScan,
      onJoin: vi.fn(),
      onClose: vi.fn(),
    });
    expect(
      await screen.findByText("No Wi-Fi networks found nearby."),
    ).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Look again" }));
    await waitFor(() =>
      expect(
        screen.getByText("Could not look for networks. Try again."),
      ).toBeTruthy(),
    );
  });
});

describe("the touch keyboard", () => {
  it("types letters, shifted letters, symbols and spaces, deletes, and stops at the limit", async () => {
    let value = "";
    const onChange = vi.fn((next: string) => (value = next));
    const { rerender } = render(Keyboard, { value, onChange, max: 3 });
    await fireEvent.click(screen.getByRole("button", { name: "a" }));
    expect(onChange).toHaveBeenLastCalledWith("a");
    await rerender({ value, onChange, max: 3 });
    await fireEvent.click(screen.getByRole("button", { name: "123#" }));
    await fireEvent.click(screen.getByRole("button", { name: "1" }));
    await rerender({ value, onChange, max: 3 });
    await fireEvent.click(screen.getByRole("button", { name: "Space" }));
    await rerender({ value, onChange, max: 3 });
    expect(value).toBe("a1 ");
    await fireEvent.click(screen.getByRole("button", { name: "2" }));
    expect(value).toBe("a1 ");
    await fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(value).toBe("a1");
    await fireEvent.click(screen.getByRole("button", { name: "ABC" }));
    expect(screen.getByRole("button", { name: "q" })).toBeTruthy();
  });
});
