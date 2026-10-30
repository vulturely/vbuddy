<script lang="ts">
  import { onMount } from "svelte";
  const { now = () => new Date() }: { now?: () => Date } = $props();
  let current = $state(new Date());
  const time = $derived(
    current.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }),
  );
  const date = $derived(
    current.toLocaleDateString([], {
      weekday: "long",
      month: "long",
      day: "numeric",
    }),
  );
  onMount(() => {
    current = now();
    const timer = setInterval(() => (current = now()), 1000);
    return () => clearInterval(timer);
  });
</script>

<section class="clock" aria-label="Clock">
  <time class="clock-time" datetime={current.toISOString()}>{time}</time>
  <p class="clock-date">{date}</p>
</section>
