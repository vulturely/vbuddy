<script lang="ts">
  import type { DisplayState } from "../domain/display";
  const { state }: { state: DisplayState } = $props();
</script>

<div class="onion" data-state={state}>
  <svg
    viewBox="0 0 360 390"
    role="img"
    aria-label="Buddy, your friendly onion companion"
  >
    <defs>
      <radialGradient id="bulb" cx="38%" cy="33%" r="78%">
        <stop offset="0" stop-color="#fffef3" />
        <stop offset="0.7" stop-color="#f3efd8" />
        <stop offset="1" stop-color="#ddd9b8" />
      </radialGradient>
      <linearGradient id="leaf" x1="0" y1="0" x2="1" y2="1">
        <stop stop-color="#9cad71" /><stop offset="1" stop-color="#567451" />
      </linearGradient>
      <radialGradient id="cheek"
        ><stop stop-color="#e5b19c" stop-opacity="0.68" /><stop
          offset="1"
          stop-color="#e5b19c"
          stop-opacity="0"
        /></radialGradient
      >
    </defs>
    <ellipse
      class="ground"
      cx="180"
      cy="359"
      rx="94"
      ry="11"
      fill="#a7ad89"
      opacity="0.17"
    />
    <g class="buddy-body">
      <g
        class="leaves"
        fill="url(#leaf)"
        stroke="#5e7850"
        stroke-width="1.8"
        stroke-linejoin="round"
      >
        <path d="M176 158C157 130 123 103 122 49C146 60 171 101 182 151Z" />
        <path d="M178 151C169 117 165 73 188 25C202 62 196 104 185 154Z" />
        <path d="M184 155C190 119 222 74 248 65C244 110 216 137 188 163Z" />
      </g>
      <path
        d="M180 130C170 159 126 169 99 207C54 268 80 341 169 347C264 353 306 287 270 223C244 177 191 160 180 130Z"
        fill="url(#bulb)"
        stroke="#c8c8a6"
        stroke-width="2"
      />
      <g fill="none" stroke="#d7d6b8" stroke-width="1.6" opacity="0.7">
        <path d="M174 151C119 209 108 289 153 338" /><path
          d="M184 154C224 210 250 281 208 340"
        />
        <path d="M166 168C96 230 98 303 132 328" /><path
          d="M199 173C267 232 262 296 230 326"
        />
      </g>
      <path
        d="M89 270C68 267 60 282 63 293C71 299 79 289 88 288"
        fill="#f4f0da"
        stroke="#c8c8a6"
        stroke-width="2"
      />
      <path
        class="wave"
        d="M275 266C293 253 305 256 308 266C306 277 292 281 279 284"
        fill="#f4f0da"
        stroke="#c8c8a6"
        stroke-width="2"
      />
      <ellipse cx="128" cy="283" rx="24" ry="16" fill="url(#cheek)" />
      <ellipse cx="230" cy="283" rx="24" ry="16" fill="url(#cheek)" />
      <g class="eyes" fill="#374a37">
        <g class="eye"
          ><ellipse cx="143" cy="257" rx="8" ry="12" /><circle
            cx="146"
            cy="253"
            r="2.5"
            fill="#fffdf3"
          /></g
        >
        <g class="eye"
          ><ellipse cx="216" cy="257" rx="8" ry="12" /><circle
            cx="219"
            cy="253"
            r="2.5"
            fill="#fffdf3"
          /></g
        >
      </g>
      {#if state === "speaking"}
        <ellipse
          class="talking-mouth"
          cx="180"
          cy="284"
          rx="12"
          ry="10"
          fill="#596044"
        />
        <path
          d="M173 289Q180 285 187 289"
          fill="none"
          stroke="#dc9f8b"
          stroke-width="3"
          stroke-linecap="round"
        />
      {:else}
        <path
          class="smile"
          d="M165 281Q180 298 195 281"
          fill="none"
          stroke="#596044"
          stroke-width="3.5"
          stroke-linecap="round"
        />
      {/if}
      {#if state === "listening"}
        <g
          class="listening-lines"
          fill="none"
          stroke="#91a16b"
          stroke-width="3"
          stroke-linecap="round"
        >
          <path d="M300 199Q310 207 309 219" /><path
            d="M316 188Q333 204 329 224"
          />
        </g>
      {/if}
      <g fill="none" stroke="#b3b08b" stroke-width="1.7" stroke-linecap="round">
        <path d="M166 347Q161 357 156 357" /><path d="M180 348V357" /><path
          d="M193 347Q199 357 204 357"
        />
      </g>
    </g>
  </svg>
</div>

<style>
  .onion {
    width: 100%;
    filter: drop-shadow(0 14px 20px #737b4910);
  }
  svg {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
  }
  .buddy-body {
    transform-origin: 180px 345px;
    animation: breathe 5s ease-in-out infinite;
  }
  .eye {
    transform-box: fill-box;
    transform-origin: center;
    animation: blink 6.3s infinite;
  }
  .eye:nth-child(2) {
    animation-delay: 0.02s;
  }
  .wave {
    transform-origin: 280px 278px;
  }
  [data-state="listening"] .wave {
    animation: attentive 2.8s ease-in-out infinite;
  }
  [data-state="speaking"] .talking-mouth {
    transform-box: fill-box;
    transform-origin: center;
    animation: talk 0.34s ease-in-out infinite alternate;
  }
  [data-state="muted"] .eye,
  [data-state="offline"] .eye {
    animation-duration: 9s;
  }
  [data-state="offline"] {
    opacity: 0.85;
  }
  .listening-lines {
    animation: attentive 1.7s ease-in-out infinite;
  }
  @keyframes breathe {
    0%,
    100% {
      transform: translateY(0) rotate(-1deg);
    }
    50% {
      transform: translateY(-6px) rotate(1deg);
    }
  }
  @keyframes blink {
    0%,
    43%,
    47%,
    100% {
      transform: scaleY(1);
    }
    45% {
      transform: scaleY(0.12);
    }
  }
  @keyframes talk {
    from {
      transform: scaleY(0.45);
    }
    to {
      transform: scaleY(1);
    }
  }
  @keyframes attentive {
    0%,
    100% {
      opacity: 0.65;
      transform: rotate(0);
    }
    50% {
      opacity: 1;
      transform: rotate(-3deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .buddy-body,
    .eye,
    .wave,
    .talking-mouth,
    .listening-lines {
      animation: none !important;
    }
  }
</style>
