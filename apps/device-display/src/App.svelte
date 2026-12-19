<script lang="ts">
  import { onMount } from "svelte";
  import type { BuddyService } from "./modules/buddy/services/buddy-service";
  import BuddyScreen from "./modules/buddy/views/BuddyScreen.svelte";
  const { service }: { service: BuddyService } = $props();
  onMount(() => {
    service.start();
    return () => service.stop();
  });
</script>

<BuddyScreen
  model={$service}
  onMute={() => service.mute()}
  onUnmute={() => service.unmute()}
  onVolume={(level) => service.setVolume(level)}
  onTheme={(theme) => service.setTheme(theme)}
  onScan={() => service.scanWifi()}
  onJoin={(ssid, password, pin) => service.joinWifi(ssid, password, pin)}
  onCode={(kind, pin) => service.setupCode(kind, pin)}
  onCodeClosed={() => service.clearSetupCode()}
/>
