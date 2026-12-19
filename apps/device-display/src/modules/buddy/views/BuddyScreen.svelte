<script lang="ts">
  import type { BuddyViewModel } from "../domain/display";
  import OnionBuddy from "./OnionBuddy.svelte";
  import Conversation from "./Conversation.svelte";
  import Controls from "./Controls.svelte";
  import Clock from "./Clock.svelte";
  import WifiPanel from "./WifiPanel.svelte";
  import PairingPanel from "./PairingPanel.svelte";
  import type {
    JoinResult,
    SetupKind,
    SetupResult,
    Theme,
    WifiNetwork,
  } from "../domain/display";
  const idle = () => Promise.resolve();
  const {
    model,
    onMute = idle,
    onUnmute = idle,
    onVolume = idle,
    onTheme = idle,
    onScan = () => Promise.resolve([]),
    onJoin = () => Promise.resolve({ ok: false, reason: "failed" }),
    onCode = () => Promise.resolve({ ok: false, reason: "failed" }),
    onCodeClosed = () => {},
    now,
  }: {
    model: BuddyViewModel;
    onMute?: () => Promise<void>;
    onUnmute?: () => Promise<void>;
    onVolume?: (level: number) => Promise<void>;
    onTheme?: (theme: Theme) => Promise<void>;
    onScan?: () => Promise<WifiNetwork[]>;
    onJoin?: (
      ssid: string,
      password: string | null,
      pin: string,
    ) => Promise<JoinResult>;
    onCode?: (kind: SetupKind, pin: string) => Promise<SetupResult>;
    onCodeClosed?: () => void;
    now?: () => Date;
  } = $props();
  let wifiOpen = $state(false);
  let pairOpen = $state(false);
  /** Swiping left shows the clock; swiping right comes back to Buddy. */
  let page = $state<"buddy" | "clock">("buddy");
  let start: number | null = null;
  const SWIPE = 60;
  function swipeEnd(event: PointerEvent) {
    if (start === null) return;
    const moved = event.clientX - start;
    start = null;
    if (moved <= -SWIPE) page = "clock";
    else if (moved >= SWIPE) page = "buddy";
  }
</script>

<div
  class="buddy-screen"
  data-state={model.state}
  data-page={page}
  data-theme={model.theme}
  onpointerdown={(event) => (start = event.clientX)}
  onpointerup={swipeEnd}
  onpointercancel={() => (start = null)}
  role="presentation"
>
  <header class="topbar">
    <div class="wordmark">
      <span class="brand-sprout" aria-hidden="true">⌁</span>buddy<span
        class="brand-dot">.</span
      >
    </div>
    <div
      class="status"
      class:offline={model.state === "offline"}
      class:waiting={model.state === "waiting"}
      class:quiet={model.state === "muted"}
    >
      <span class="status-dot" aria-hidden="true"></span><span
        >{model.status}</span
      >
    </div>
  </header>
  {#if page === "clock"}
    <main class="clock-page"><Clock {now} /></main>
  {:else}
    <main class:has-chat={model.messages.length > 0}>
      <section class="companion" aria-label="Buddy">
        <div class="mascot-stage">
          <span class="sparkle sparkle-one" aria-hidden="true">✧</span
          ><OnionBuddy state={model.state} /><span
            class="sparkle sparkle-two"
            aria-hidden="true">✦</span
          >
        </div>
        <div class="greeting">
          <h1>{model.title}</h1>
          <p>{model.caption}</p>
        </div>
      </section>
      {#if model.messages.length > 0}<Conversation
          messages={model.messages}
        />{/if}
    </main>
  {/if}
  <footer>
    <Controls
      {model}
      {onMute}
      {onUnmute}
      {onVolume}
      {onTheme}
      onWifi={() => (wifiOpen = true)}
      onPair={() => (pairOpen = true)}
    />
    <nav class="pages" aria-label="Screens">
      <button
        type="button"
        aria-label="Buddy"
        aria-current={page === "buddy" ? "page" : undefined}
        onclick={() => (page = "buddy")}
      ></button>
      <button
        type="button"
        aria-label="Clock"
        aria-current={page === "clock" ? "page" : undefined}
        onclick={() => (page = "clock")}
      ></button>
    </nav>
  </footer>
  {#if wifiOpen}
    <WifiPanel
      network={model.network}
      {onScan}
      {onJoin}
      onClose={() => (wifiOpen = false)}
    />
  {/if}
  {#if pairOpen}
    <PairingPanel
      network={model.network}
      {onCode}
      onClose={() => {
        pairOpen = false;
        onCodeClosed();
      }}
    />
  {/if}
</div>
