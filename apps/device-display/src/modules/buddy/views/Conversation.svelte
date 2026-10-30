<script lang="ts">
  import { tick } from "svelte";
  import type { Message } from "../domain/display";
  const { messages }: { messages: readonly Message[] } = $props();
  let log: HTMLDivElement | undefined = $state();
  $effect(() => {
    if (messages.length === 0) return;
    void tick().then(() => {
      if (log) log.scrollTop = log.scrollHeight;
    });
  });
</script>

<section class="conversation" aria-label="Our conversation">
  <div class="conversation-heading">
    <span class="eyebrow">OUR CONVERSATION</span><span
      class="chat-decoration"
      aria-hidden="true">✦</span
    >
  </div>
  <div class="messages" role="log" aria-label="Conversation" bind:this={log}>
    {#each messages as message (message.id)}
      <article class:user={message.role === "user"} class="message">
        <span class="speaker">{message.role === "user" ? "You" : "Buddy"}</span>
        <p>{message.text}</p>
      </article>
    {/each}
  </div>
</section>

<style>
  .conversation {
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    align-self: stretch;
    padding: 8px 0 4px 20px;
  }
  .conversation-heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 8px 13px 5px;
  }
  .chat-decoration {
    color: #adb991;
    font-size: 20px;
  }
  .messages {
    overflow: auto;
    overscroll-behavior: contain;
    scrollbar-width: thin;
    scrollbar-color: #c9d0b8 transparent;
    padding: 3px 8px 10px 3px;
    outline-offset: -2px;
  }
  .message {
    margin: 0 24px 13px 0;
    padding: 13px 18px 15px;
    border: 1px solid #e4e7d9;
    border-radius: 5px 21px 21px 21px;
    background: #fffef8;
    box-shadow: 0 3px 8px #4f603304;
  }
  .message.user {
    margin: 0 0 13px 24px;
    background: #eee6cf;
    border-color: #e7dec4;
    border-radius: 21px 5px 21px 21px;
  }
  .speaker {
    display: block;
    font-size: 11px;
    font-weight: 650;
    letter-spacing: 0.04em;
    color: #687659;
    margin-bottom: 5px;
  }
  p {
    margin: 0;
    font-size: clamp(15px, 1.9vw, 18px);
    line-height: 1.5;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }
  @media (max-width: 620px) {
    .conversation {
      padding: 4px 0 0;
    }
    .message {
      padding: 12px 16px;
    }
    .conversation-heading {
      padding-bottom: 10px;
    }
  }
</style>
