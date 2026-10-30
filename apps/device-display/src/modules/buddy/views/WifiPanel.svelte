<script lang="ts">
  import type {
    BuddyViewModel,
    JoinResult,
    WifiNetwork,
  } from "../domain/display";
  import { validPassword } from "../services/wifi";
  import Keyboard from "./Keyboard.svelte";
  const {
    network,
    onScan,
    onJoin,
    onClose,
  }: {
    network: BuddyViewModel["network"];
    onScan: () => Promise<WifiNetwork[]>;
    onJoin: (
      ssid: string,
      password: string | null,
      pin: string,
    ) => Promise<JoinResult>;
    onClose: () => void;
  } = $props();
  type Step = "list" | "password" | "pin" | "joining" | "done";
  let step = $state<Step>("list");
  let networks = $state<WifiNetwork[]>([]);
  let scanning = $state(false);
  let chosen = $state<WifiNetwork | null>(null);
  let password = $state("");
  let reveal = $state(false);
  let pin = $state("");
  let message = $state("");

  async function scan() {
    scanning = true;
    message = "";
    try {
      networks = await onScan();
      if (!networks.length) message = "No Wi-Fi networks found nearby.";
    } catch {
      message = "Could not look for networks. Try again.";
    } finally {
      scanning = false;
    }
  }
  function choose(next: WifiNetwork) {
    chosen = next;
    password = "";
    pin = "";
    message = "";
    step = next.secure ? "password" : "pin";
  }
  function back() {
    message = "";
    if (step === "pin" && chosen?.secure) step = "password";
    else step = "list";
  }
  async function join() {
    if (!chosen) return;
    const target = chosen;
    step = "joining";
    message = "";
    try {
      const result = await onJoin(
        target.ssid,
        target.secure ? password : null,
        pin,
      );
      pin = "";
      if (result.ok) {
        password = "";
        step = "done";
        message = `Connected to ${target.ssid}.`;
      } else if (result.reason === "pin") {
        step = "pin";
        message = "That PIN is not right.";
      } else if (result.reason === "locked") {
        step = "pin";
        message = "Too many wrong PINs. Try again in a few minutes.";
      } else {
        step = target.secure ? "password" : "list";
        message = `Could not join ${target.ssid}. Check the password and try again.`;
      }
    } catch {
      pin = "";
      step = "list";
      message = "Wi-Fi is unavailable right now.";
    }
  }
  $effect(() => {
    if (network.pinSet) void scan();
  });
</script>

<div class="wifi-panel" role="dialog" aria-modal="true" aria-label="Wi-Fi">
  <header class="wifi-head">
    <h2>Wi-Fi</h2>
    <button type="button" class="control" onclick={onClose}>Close</button>
  </header>
  {#if !network.pinSet}
    <p class="wifi-note">
      A grown-up needs to set a screen PIN in the FamBuddy app before Wi-Fi can
      be changed here.
    </p>
  {:else if step === "list"}
    <div class="wifi-actions">
      <p class="wifi-note">
        {network.ssid
          ? `Connected to ${network.ssid}.`
          : "Not connected to Wi-Fi."}
      </p>
      <button
        type="button"
        class="control"
        disabled={scanning}
        onclick={() => void scan()}
        >{scanning ? "Looking…" : "Look again"}</button
      >
    </div>
    <ul class="wifi-list" aria-label="Nearby networks">
      {#each networks as item (item.ssid)}
        <li>
          <button type="button" class="wifi-item" onclick={() => choose(item)}>
            <span>{item.ssid}</span>
            <small
              >{item.active ? "In use · " : ""}{item.secure ? "Locked" : "Open"} ·
              {item.signal}%</small
            >
          </button>
        </li>
      {/each}
    </ul>
  {:else if step === "password" && chosen}
    <p class="wifi-note">Password for {chosen.ssid}</p>
    <div class="wifi-entry">
      <output aria-label="Password" class="wifi-field"
        >{reveal ? password : "•".repeat(password.length)}</output
      >
      <button
        type="button"
        class="control"
        aria-pressed={reveal}
        onclick={() => (reveal = !reveal)}>{reveal ? "Hide" : "Show"}</button
      >
    </div>
    <Keyboard value={password} onChange={(next) => (password = next)} />
    <div class="wifi-actions">
      <button type="button" class="control" onclick={back}>Back</button>
      <button
        type="button"
        class="control"
        disabled={!validPassword(password)}
        onclick={() => {
          message = "";
          step = "pin";
        }}>Next</button
      >
    </div>
  {:else if step === "pin" && chosen}
    <p class="wifi-note">Grown-up PIN to join {chosen.ssid}</p>
    <output aria-label="PIN" class="wifi-field">{"•".repeat(pin.length)}</output
    >
    <div class="pin-pad" role="group" aria-label="PIN pad">
      {#each ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"] as digit (digit)}
        <button
          type="button"
          class="key"
          onclick={() => {
            if (pin.length < 8) pin += digit;
          }}>{digit}</button
        >
      {/each}
      <button
        type="button"
        class="key"
        aria-label="Delete"
        onclick={() => (pin = pin.slice(0, -1))}>⌫</button
      >
    </div>
    <div class="wifi-actions">
      <button type="button" class="control" onclick={back}>Back</button>
      <button
        type="button"
        class="control"
        disabled={pin.length < 4}
        onclick={() => void join()}>Join</button
      >
    </div>
  {:else if step === "joining" && chosen}
    <p class="wifi-note" role="status">Joining {chosen.ssid}…</p>
  {:else}
    <button type="button" class="control" onclick={onClose}>Done</button>
  {/if}
  {#if message}<p class="wifi-message" role="status">{message}</p>{/if}
</div>
