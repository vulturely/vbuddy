<script lang="ts">
  /** A touch keyboard for the Buddy's screen, which has no physical one. */
  const {
    value,
    onChange,
    max = 63,
  }: {
    value: string;
    onChange: (value: string) => void;
    max?: number;
  } = $props();
  let shifted = $state(false);
  let symbols = $state(false);
  const letters = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
  const others = ["1234567890", "-/:;()&@\"'", ".,?!_#%*+=", "<>[]{}~^$|\\"];
  const rows = $derived(
    symbols
      ? others
      : letters.map((row) => (shifted ? row.toUpperCase() : row)),
  );
  function type(key: string) {
    if (value.length >= max) return;
    onChange(value + key);
    if (shifted) shifted = false;
  }
</script>

<div class="keyboard" role="group" aria-label="Keyboard">
  {#each rows as row (row)}
    <div class="key-row">
      {#each [...row] as key (key)}
        <button type="button" class="key" onclick={() => type(key)}
          >{key}</button
        >
      {/each}
    </div>
  {/each}
  <div class="key-row">
    <button
      type="button"
      class="key wide"
      aria-pressed={shifted}
      disabled={symbols}
      onclick={() => (shifted = !shifted)}>Shift</button
    >
    <button
      type="button"
      class="key wide"
      onclick={() => {
        symbols = !symbols;
        shifted = false;
      }}>{symbols ? "ABC" : "123#"}</button
    >
    <button type="button" class="key space" onclick={() => type(" ")}
      >Space</button
    >
    <button
      type="button"
      class="key wide"
      aria-label="Delete"
      onclick={() => onChange(value.slice(0, -1))}>⌫</button
    >
  </div>
</div>
