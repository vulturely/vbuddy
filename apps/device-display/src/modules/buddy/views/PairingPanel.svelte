<script lang="ts">
  import type {
    BuddyViewModel,
    SetupKind,
    SetupResult,
  } from "../domain/display";
  import { refusalMessage } from "../services/pairing";
  const {
    network,
    onCode,
    onClose,
  }: {
    network: BuddyViewModel["network"];
    onCode: (kind: SetupKind, pin: string) => Promise<SetupResult>;
    onClose: () => void;
  } = $props();
  let step = $state<"pin" | "asking" | "showing">("pin");
  let kind = $state<SetupKind>("lan");
  let pin = $state("");
  let qr = $state("");
  let message = $state("");

  async function ask() {
    step = "asking";
    message = "";
    try {
      const result = await onCode(kind, pin);
      pin = "";
      if (result.ok) {
        qr = result.url;
        step = "showing";
      } else {
        step = "pin";
        message = refusalMessage(result.reason);
      }
    } catch {
      pin = "";
      step = "pin";
      message = "Could not show a code. Try again.";
    }
  }
</script>

<div class="wifi-panel" role="dialog" aria-modal="true" aria-label="Pair">
  <header class="wifi-head">
    <h2>Pair a phone</h2>
    <button type="button" class="control" onclick={onClose}>Close</button>
  </header>
  {#if !network.pinSet}
    <p class="wifi-note">
      A grown-up needs to set a screen PIN in the FamBuddy app before a code can
      be shown here.
    </p>
  {:else if step === "showing"}
    <p class="wifi-note">
      Scan this with the FamBuddy app. It works once, and only for a couple of
      minutes.
    </p>
    <img class="setup-qr" src={qr} alt="Setup code to scan" />
    <button type="button" class="control" onclick={onClose}>Done</button>
  {:else if step === "asking"}
    <p class="wifi-note" role="status">Asking Buddy…</p>
  {:else}
    <div class="wifi-actions" role="group" aria-label="Where the phone is">
      <button
        type="button"
        class="control"
        aria-pressed={kind === "lan"}
        onclick={() => (kind = "lan")}>At home</button
      >
      <button
        type="button"
        class="control"
        aria-pressed={kind === "relay"}
        onclick={() => (kind = "relay")}>Away from home</button
      >
    </div>
    <p class="wifi-note">Grown-up PIN</p>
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
      <button
        type="button"
        class="control"
        disabled={pin.length < 4}
        onclick={() => void ask()}>Show the code</button
      >
    </div>
  {/if}
  {#if message}<p class="wifi-message" role="status">{message}</p>{/if}
</div>
