<script lang="ts">
  import type { BuddyViewModel, Theme } from "../domain/display";
  const {
    model,
    onMute,
    onUnmute,
    onVolume,
    onTheme,
    onWifi,
    onPair,
  }: {
    model: BuddyViewModel;
    onMute: () => Promise<void>;
    onUnmute: () => Promise<void>;
    onVolume: (level: number) => Promise<void>;
    onTheme: (theme: Theme) => Promise<void>;
    onWifi: () => void;
    onPair: () => void;
  } = $props();
  const online = $derived(model.network.internet === "full");
  const wifiLabel = $derived(
    !model.network.ssid
      ? "No Wi-Fi"
      : online
        ? `${model.network.ssid} · Online`
        : model.network.internet === "unknown"
          ? model.network.ssid
          : `${model.network.ssid} · No internet`,
  );
  let problem = $state("");
  let dragging = $state<number | null>(null);
  const volume = $derived(dragging ?? model.volume);
  const offline = $derived(model.state === "offline");

  async function attempt(action: () => Promise<void>) {
    problem = "";
    try {
      await action();
    } catch {
      problem = "The Buddy could not do that. Try again.";
    }
  }
  function settle(event: Event) {
    const level = Number((event.currentTarget as HTMLInputElement).value);
    void attempt(() => onVolume(level)).finally(() => (dragging = null));
  }
</script>

<div class="controls" aria-label="Buddy controls">
  {#if model.mute === "parent"}
    <button class="control mic off" type="button" disabled
      ><svg class="icon" viewBox="0 0 24 24" aria-hidden="true"
        ><rect x="9" y="3" width="6" height="11" rx="3" /><path
          d="M5 11a7 7 0 0 0 14 0M12 18v3M4 4l16 16"
        /></svg
      >A grown-up paused listening</button
    >
  {:else if model.mute === "screen"}
    <button
      class="control mic off"
      type="button"
      disabled={offline}
      onclick={() => void attempt(onUnmute)}
      ><svg class="icon" viewBox="0 0 24 24" aria-hidden="true"
        ><rect x="9" y="3" width="6" height="11" rx="3" /><path
          d="M5 11a7 7 0 0 0 14 0M12 18v3M4 4l16 16"
        /></svg
      >Turn listening on</button
    >
  {:else}
    <button
      class="control mic"
      type="button"
      disabled={offline}
      onclick={() => void attempt(onMute)}
      ><svg class="icon" viewBox="0 0 24 24" aria-hidden="true"
        ><rect x="9" y="3" width="6" height="11" rx="3" /><path
          d="M5 11a7 7 0 0 0 14 0M12 18v3"
        /></svg
      >Mute microphone</button
    >
  {/if}
  <div class="control volume">
    <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"
      ><path
        d="M4 9h4l5-4v14l-5-4H4zM16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11"
      /></svg
    >
    <input
      type="range"
      aria-label="Volume"
      min="0"
      max="100"
      step="5"
      value={volume}
      disabled={offline}
      oninput={(event) =>
        (dragging = Number((event.currentTarget as HTMLInputElement).value))}
      onchange={settle}
    />
    <span class="volume-level" aria-hidden="true">{volume}%</span>
  </div>
  {#if model.wakeWord}
    <p class="control wake-word">Say “{model.wakeWord}”</p>
  {/if}
  <p
    class="control camera"
    class:watching={model.camera === "watching"}
    role="status"
  >
    <span class="camera-dot" aria-hidden="true"></span>{model.camera ===
    "watching"
      ? "A grown-up is watching"
      : model.camera === "on"
        ? "Camera on"
        : "Camera off"}
  </p>
  <button
    type="button"
    class="control wifi"
    class:down={!online && model.network.internet !== "unknown"}
    aria-label={`Wi-Fi: ${wifiLabel}`}
    onclick={onWifi}>{wifiLabel}</button
  >
  <button type="button" class="control" disabled={offline} onclick={onPair}
    >Pair a phone</button
  >
  <button
    type="button"
    class="control"
    disabled={offline}
    onclick={() =>
      void attempt(() => onTheme(model.theme === "dark" ? "light" : "dark"))}
    >{model.theme === "dark" ? "Light theme" : "Dark theme"}</button
  >
  {#if problem}<p class="control problem" role="alert">{problem}</p>{/if}
</div>
{#if model.preview}
  <img
    class="camera-preview"
    src={model.preview}
    alt="What the camera is showing a grown-up"
  />
{/if}
