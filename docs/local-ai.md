# On-device AI

A FamBuddy with enough memory and a license for it answers questions with a small AI model that runs on the Pi itself, and one with a camera can [read a page held up to it](#reading-with-the-camera). A child's question never leaves the house on its own: only the on-device AI answers it, and when it cannot, FamBuddy says so and a parent decides. Every answer, from the device or the cloud, still waits for a parent's approval before it is spoken. A few [basic actions](#basic-actions) (the time, timers, volume, a calculation) need no AI at all and are answered at once.

## What runs where

| Piece | Where | What it does |
| --- | --- | --- |
| Model | `/var/lib/fambuddy-ai/models/qwen2.5-1.5b-instruct-q4_k_m.gguf` | Qwen2.5-1.5B-Instruct, 4-bit `Q4_K_M`, SHA-256 `6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e` |
| Server | `fambuddy-ai.service`, `/opt/fambuddy/libexec/llama-server` (or `llama-server-dotprod`) | llama.cpp `v0.8.0` (source SHA-256 `51b1e025d7b12e83fa55736e65bc254acd9d23e49f546be7531368fef82210ee`), listening on `127.0.0.1:8095` only |
| Routing | the hub (`fambuddy-hub`) | Decides who answers, asks the server over loopback, records the answer for approval; picks the story instructions and checks arithmetic |
| Fixed reply | the FamBuddy (`fambuddy-agent`) | Speaks the fixed sentence like an announcement |
| Basic actions | the FamBuddy (`fambuddy-agent`) | Time, date, timers, volume, "stop listening" and the calculator, without any AI |

The release archive carries two builds of `llama-server` from the same pinned, checksum-verified source: a baseline Armv8 build (Pi 4) and an Armv8.2 build that uses the dot-product instructions (Pi 5). The installer picks the one the CPU supports (`asimddp` in `/proc/cpuinfo`).

## Family AI mode

Each FamBuddy has a mode (`ConfigureAiMode`, parent command 23; `DeviceSettings.ai_mode` is the mode in effect):

| Mode | A parent's question |
| --- | --- |
| **Local only** (`AI_MODE_LOCAL_ONLY`, the default without a provider) | On-device AI only. If it cannot answer, the turn is cancelled, as when a provider fails. |
| **Local first, cloud when needed** (`AI_MODE_LOCAL_FIRST`, the default once a provider is configured) | On-device AI, then the configured provider when it cannot answer. |
| **Cloud only** (`AI_MODE_CLOUD_ONLY`) | The configured provider, as before on-device AI existed. |

`AI_MODE_UNSPECIFIED` in a request returns to the default. The mode is stored per device (`devices.ai_mode`, added if missing).

## The child rule

Who asked decides. A question asked aloud by a voice a parent labelled `CHILD`, or by an unlabelled voice, is a child's (`domain::policy::is_child_request`). A parent's question is one asked aloud by a `PARENT` voice, or from the parent app (`AskBuddy`).

A child's question, in every mode, goes only to the on-device AI. When the on-device AI cannot answer it, FamBuddy says at once, without an approval:

> I am unable to find an answer, please reach out to your parent for help.

and the question waits for a parent (`TURN_STAGE_NEEDS_PARENT`). Parents see the question in the turn's text and hear about it like a question to approve (an approval notice of kind `QUESTION` when server alerts are on). From there a parent can:

- **Ask cloud AI** (`AskCloud`, parent command 24): the question goes to the provider configured for that device, and its answer waits for approval as usual, marked `answered_by: CLOUD`. Refused (`FAILED_PRECONDITION`) for any turn that is not waiting for a parent, and when no provider is configured.
- **Answer it**: edit the turn into an answer (`EditTurn`, `answered_by: PARENT`) or send one from the parent app (`AnswerTurn`, `answered_by: PARENT_DEVICE`). The answer waits for approval.
- **Cancel it** (`CancelTurn`).

The hub never sends a child's question to the cloud on its own: only that explicit "Ask cloud AI" does. A turn waiting for a parent gets a fresh five-minute lifetime; changing the provider or muting cancels it.

The fixed sentence is a separate, short-lived turn (destination "FamBuddy's fixed reply", `answered_by: LOCAL`) that the hub approves itself and the FamBuddy speaks the way it speaks announcements. Its text is fixed in the hub; nothing a model or a request writes can reach it.

## When the on-device AI cannot answer

Any of these sends a child's question to a parent, and a parent's question on to the next step of the mode:

- there is no on-device AI here (the hardware does not allow it, or the release has no server);
- the device's license does not include `fambuddy.on_device_ai`;
- the server is not running or its health check (`GET /health`, every 15 seconds) fails;
- an error, or a reply cut off at the answer length limit;
- the time budget: 60 seconds for one answer, waiting for the model's turn included;
- the model's fixed uncertainty marker `[[ASK_A_PARENT]]`, which its instructions tell it to use when it is unsure or the topic is not for children;
- arithmetic that does not check out (see [Checking arithmetic](#checking-arithmetic)).

The budget fits the measured speed: on a Pi 5 (4 GB) the model reads about 46 tokens/s and writes about 5.8 tokens/s ([benchmark](local-ai-benchmark.md)), so the longest allowed answer (200 tokens) after the instructions takes about 40 seconds. A story has its own limits (below). One question runs at a time, so a question asked while a story is being written waits for it, and its 60 seconds include that wait. Approving a question returns at once; the answer reaches parents through `WatchParent` when it arrives.

Asking for a different answer (`ReviseTurn`) goes back to the AI that wrote it: an on-device answer to the on-device AI, a cloud or provider answer to the provider. A parent's own answer is routed like a new question. For a child's question only an answer from a cloud a parent chose (`AskCloud`, `answered_by: CLOUD`) goes back to the cloud; any other answer, including one sent from the parent app (`PARENT_DEVICE`), is routed like a new child question.

## Telling parents why

`DeviceSettings.local_ai_status` says whether the on-device AI can answer now, and if not, why (`domain::ai_status::LocalStatus`): `NONE` (no on-device AI on this device), `UNLICENSED` (the license lacks On-device AI), `STARTING` (installed and licensed, the model not answering yet) or `READY`. `local_ai` is true only when it is `READY`.

When a parent's request has no AI that may answer it, the hub refuses with `FAILED_PRECONDITION` and a message naming what each AI lacked and what to change (`domain::ai_status::NoAi`), for example:

> No AI could answer this: its on-device AI needs a FamBuddy license with On-device AI, and no AI provider is set up. Install a license with On-device AI, or choose an AI provider.

When the provider itself fails, the question is cancelled and nothing is retried, as before, and the parent's command now fails with what went wrong (`ProviderFailure`): the key refused (HTTP 401/403), the request refused (400/404, usually the model name), limited or out of credit (429), the provider's own problem (5xx), no answer in time, or the provider unreachable. Only the status is reported; the provider's response body is never shown. Other failures keep the general "AI provider unavailable" message.

## Instructions to the model

Every question is sent with no tools, after the speaker's recent approved exchanges on this device (see Conversation history in `fambuddy-architecture.md`; exact calculations are sent alone), with fixed kid-safe instructions: answer in two to four short, simple sentences a young child understands; be kind, honest and encouraging; no lists, links, code or emojis; never ask for or mention names, addresses, schools, phone numbers or other personal details; reply with exactly `[[ASK_A_PARENT]]` when unsure or when the question is about something unsafe or not meant for children (violence, weapons, drugs, alcohol, self-harm, sex, scary topics, medical, legal or emergency situations). The text is `SYSTEM_PROMPT` in `crates/fambuddy/src/domain/local_ai.rs`.

## Stories

A story request is routed like any other question (a child's only to the on-device AI; a parent's by the mode), its question still waits for approval, and its answer still waits for a parent's approval before it is spoken. When the on-device AI tells it, it gets story instructions instead (`STORY_PROMPT`: one complete, gentle story of about 300 to 350 words with a calm, happy ending, simple words, nothing scary, violent, sad or unsafe, no personal details, and `[[ASK_A_PARENT]]` for a story not meant for children), up to 640 tokens and 150 seconds (640 tokens at 5.8 tokens/s is about 110 seconds). A different version (`ReviseTurn`) keeps the story instructions. A story the on-device AI cannot tell follows the usual rules: the fixed reply for a child, the next step of the mode for a parent.

A request is a story request when, after an optional "please", "can you", "could you", "would you" or "will you", it is exactly:

- "tell me a", "tell us a", "read me a", "make up a" or "i want a";
- at most two of "bedtime", "short", "little", "funny", "silly", "new", "nice";
- "story";
- nothing more, or "about", "with", "where", "of" or "for" followed by what the story is about.

For example "tell me a bedtime story about a dragon" or "can you make up a funny story with a robot". "Tell me a story now" or "tell me a joke" are ordinary questions.

## Homework for parents

A parent's app can ask the FamBuddy's on-device AI to write homework (`GenerateHomework`, answered in `ParentCommandResponse.homework`). The FamBuddy app tries this first when a parent uses AI in **Learning → Homework** or types `/homework` in a FamBuddy chat, and uses the cloud (Family AI on a parent device, then the family server) only when no FamBuddy can write it.

- **Parents only, never spoken.** The draft goes straight back to the parent who asked. Nothing is stored, spoken or shown on the FamBuddy, and it reaches a child only after the parent reviews and saves it.
- **Same gate as answers.** It needs a running model and a license that includes On-device AI (`Hub::local_ready`), and the parent must be paired with that device (otherwise `PERMISSION_DENIED`). Without a ready, licensed model the hub refuses with `FAILED_PRECONDITION` and the app falls back to the cloud.
- **Never queued.** It shares the model's single turn with spoken answers but never waits for it: while the model is busy, homework is refused at once (`FAILED_PRECONDITION`) and the app uses the cloud. A spoken question asked while a draft is being written (up to 150 s) may run out of its own time and is then handled as when the model cannot answer.
- **Limits.**
  - At most `homework::MAX_TOKENS` (700) tokens within `homework::TIME_BUDGET` (150 s).
  - 1 to 10 questions; a subject of at most 80 characters.
- **Structured reply.** The reply is held to a JSON schema through llama-server's `response_format`. Blank questions are dropped and extra ones are cut. A reply that still isn't such JSON counts as no draft.
- **Arithmetic is worked out, not trusted.** A small model gets sums wrong (for example 7 + 13 = 15). It is told to write arithmetic as plain calculations ("What is 7 + 13?"). The hub then works out every calculation or simple equation it can read with the same exact checker as spoken answers (`Expected`), and the answer becomes just that exact number: "1 + 9 = 10" becomes "10". A right answer that is already just a number or fraction ("3/4") is kept as written. Results without a short exact decimal (such as 1/3) and other answers are kept for the parent to review.
- **Home network only.** It isn't offered over the away-from-home relay, so away from home the cloud is used.

## Checking arithmetic

When a question is a calculation the calculator below reads with certainty ("what is 37 times 48", "what's 15 percent of 80") or a linear equation in x with exactly one solution ("solve 2x + 3 = 7", "what is x if 10% of x = 3", "if 3(x - 1) = x + 5 what is x"), the hub knows the exact result. The on-device answer's final number (the last number in digits, or in words when it has no digits; "3/4" is a fraction, and a minus sign or "minus"/"negative" right before it counts) must equal it; a decimal may round it to the places it shows ("3.33" for 10 ÷ 3). An answer that disagrees counts as no answer: a child's question gets the fixed reply and waits for a parent, a parent's goes on to the cloud in local-first mode. An answer that states no number is not contradicted; a question the calculator cannot read with certainty (word problems, x², x in a denominator, results that are not exact) is not checked. The cloud's and parents' answers are not checked.

## Basic actions

A few requests are done by the FamBuddy itself, by voice, without any AI: instantly, exactly, and without an approval, because the reply is a fixed sentence or an exact result. The device agent recognizes them in what was heard after the wake word and never sends them to the hub as questions, to an AI or to any cloud. The reply is spoken in the device's own voice (never the family server's), shown on its screen, and shown to parents as a live caption (`ActionSpoken`, never stored).

Matching is exact and in English: the whole request, in lowercase words, must be one of these, after an optional leading "please", "can you", "could you", "would you" or "will you" and an optional trailing "please". Numbers may be digits or words ("ten", "thirty seven", "one hundred and five", "two and a half"). Anything else is an ordinary question.

| Action | Phrases | Reply |
| --- | --- | --- |
| Time | "what time is it" (+ "now", "right now"), "what is the time" (+ "now"), "tell me the time", "do you know what time it is" | "It is 3:05 PM." |
| Date | "what is the date" (+ "today"), "what is today's date", "what date is it" (+ "today"), "what day is it" (+ "today"), "what day is today", "what is today", "what day of the week is it", "tell me the date" | "Today is Thursday, October 29, 2026." |
| Set a timer | "set a timer for …", "set timer for …", "set the timer for …", "start a timer for …", "start timer for …", "timer for …", "set a … timer", "start a … timer" | "Okay, a 10 minute timer, starting now." |
| Time left | "how long is left", "how much time is left", "how long left", "how much longer", "how long is left on the/my timer", "how much time is left on the/my timer(s)" | "Your 10 minute timer has 4 minutes and 12 seconds left." |
| Cancel | "cancel", "stop", "delete" or "clear", then "the timer", "my timer" or "timer" (the next to finish), "the/my … timer" (that length), "the timers", "all timers", "all the timers", "all my timers" | "I cancelled your 10 minute timer." |
| Louder | "louder", "a bit louder", "volume up", "turn it up", "turn up the volume", "turn the volume up", "speak louder", "talk louder", "be louder" | "Volume 60." |
| Quieter | "quieter", "softer", "a bit quieter", "volume down", "turn it down", "turn down the volume", "turn the volume down", "speak/talk quieter", "speak/talk softer", "be quieter" | "Volume 40." |
| Set the volume | "volume …", "volume to …", "set volume to …", "set the volume to …", "change the volume to …", "turn the volume to …", with 0 to 100 and an optional "percent" | "Volume 50." |
| Stop listening | "stop listening", "stop listening to me", "mute", "mute yourself" | "Okay, I will stop listening. You can turn me back on from my screen." |
| Calculator | an optional "what is", "how much is", "calculate", "compute" or "work out", then a calculation | "The answer is 1776." |

**Timer lengths** are amounts of "second(s)", "minute(s)" or "hour(s)" ("sec", "min", "hr" too), joined by "and" or nothing: "ten minutes", "1 hour and 30 minutes", "two and a half minutes", "a minute and a half", "an hour", "half an hour". They must come to whole seconds. Timers are kept by the agent in memory: at most three at once (finished ones waiting to ring count), each up to 24 hours, and none survive a restart. A finished timer rings with "Your 10 minute timer is done." as soon as the FamBuddy may speak (connected to the hub, not muted, no live talk, no approved answer playing or waiting); one that cannot ring within a minute is dropped unheard.

**Volume and listening** follow the Buddy's screen controls exactly: the volume is the same software volume and saved preference the screen sets, in steps of 10 for "louder" and "quieter", and the new level is set before the reply so it is heard at it. "Stop listening" is a mute made at the screen, applied after the reply and undone only there; a device without a screen refuses it ("A parent can mute me in the app"), since nobody could undo it. No request lifts a mute: a muted FamBuddy does not listen, and a parent's mute cannot be lifted from the device at all.

**The calculator** reads numbers (digits, words, decimals such as "three point one four", fractions such as "three quarters", "a half", "3/4"), "plus", "minus", "take away", "times", "multiplied by", "x", "divided by", "over", "to the power of", "raised to the power of", "squared", "cubed", "percent" / "per cent" / "%" (and "… percent of …"), "square root of", "negative", parentheses and the symbols `+ - * × / ÷ ^ %`, with the usual precedence (powers group from the right, and "minus 2 squared" is -4). A bare number is not a calculation. It is a small parser over at most 48 symbols, never evaluated as code; every value is an exact fraction whose numerator and denominator stay within 10^18, powers must be whole numbers up to 128 (any power of 0, 1 or -1 is fine), and a square root that does not end is given to three places ("The answer is about 1.414."). Results are said exactly when whole or up to six decimal places, otherwise "about" to three places. When there is no answer it says so kindly: "You can't divide by zero, so that one has no answer.", "That number is too big for me to work out.", "I can't find the square root of a negative number.", or "I can only work out powers that are whole numbers."

The phrases and the calculator are `crates/fambuddy/src/domain/actions`; the replies, timers and screen controls are the agent's (`crates/fambuddy-device/src/application/services/actions.rs`, `domain/timers.rs`). Android and iOS hosts do not have basic actions yet.

## Reading with the camera

A child can hold a page up to the FamBuddy and ask it to read it or help with it. Only an enrolled voice can start it: the camera never turns on for speech whose voice nobody recognized (a TV, a visitor), which is asked as a plain question instead. It is part of on-device AI: it needs a FamBuddy with a camera, a license with `fambuddy.on_device_ai`, and a parent who turned the FamBuddy's camera on (`ConfigureCamera`; `DeviceSettings.camera_enabled`, which already needs the Live camera license). Every answer still waits for a parent's approval before it is spoken.

**Phrases.** Matching is exact and in English, with the same optional politeness as basic actions ("please", "can you", ... and a trailing "please"):

| Task | Phrases |
| --- | --- |
| Read out | "read this", "read this page", "read this (page) for me", "read this (page) to me", "what does this say", "what does this page say" |
| Help | "help me with this", "help me with this page", "help me solve this", "solve this", "what is the answer to this" |

Anything else ("read me a story", "read this book about dragons", "solve 2x + 3 = 7") is a story, a basic action or an ordinary question as before. The phrases are `crates/fambuddy/src/domain/actions/reading.rs`.

**What happens.**

1. The agent checks, in this order, and otherwise says a fixed sentence at once, without approval: a camera and the text reader were installed (`reading` in `agent.json`; "I don't have a camera to read with."), the license includes On-device AI ("Reading needs a FamBuddy license with On-device AI."), the camera is on ("A parent needs to turn on my camera for that."), and no other reading runs and the last one started at least 10 seconds ago ("I am still reading. Please wait a moment.").
2. It says "Hold it still." and the indicator shows `reading` (it blinks, like a live view).
3. When the cue has ended, the agent offers a one-time request id in the capture settings (`"still"`), only while capture is allowed, the camera is on and no live talk or view runs. The capture process, the camera's only owner, opens the camera for one photo (1280×720, after a second for the exposure; at most 5 seconds), closes it, reads the text, overwrites the photo and returns only the text (`{"action":"reading","request":…,"text":…}`). It takes at most one photo every 5 seconds whatever it is asked; the agent accepts the text once, for the request it offered, within 45 seconds, and the request lapses if the capture process does not pick it up within 10 seconds of the cue.
4. The text is cleaned: line breaks become spaces (a word split at a line's end is joined), only letters, digits, ordinary punctuation and arithmetic symbols are kept, stray marks are dropped, and it is cut at a word to at most 600 bytes. If nothing readable is left (fewer than three letters or digits, or a sum such as "2 + 2 =", or mostly marks), or no photo or text came in time, the FamBuddy says "I couldn't read that. Try holding it closer and steady." without approval.
5. **Read out:** the hub records a turn whose question is the request and whose answer is the text itself (`answered_by: LOCAL`, destination "Read from the camera"). It waits for a parent's approval before it is spoken, like any answer.
6. **Help:** the hub makes a question of the request and the text ("Solve this.\n\nThe page says:\n2x + 3 = 7") and routes it like any other: a child's only to the on-device AI (the fixed reply and `TURN_STAGE_NEEDS_PARENT` when it cannot answer), a parent's by the AI mode. The [arithmetic check](#checking-arithmetic) applies to the page: a calculation (it may end in "="), a question the calculator reads, or a linear equation in x on its own ("2x + 3 = 7").

The device sends the text in `SubmitQuestion.reading` (`CameraReading`: task and text; an additive contract field). The hub checks the camera, the license, that the request is a reading phrase for that task and that the text is cleaned and readable, and refuses anything else.

**Privacy.** The photo exists only in the capture process's memory: FFmpeg writes it to a pipe, the reader gets it on standard input and writes the text to standard output, and every buffer that held it is overwritten as soon as the text is read. It is never written to disk, never sent to the agent, the hub, the family server or any cloud, and never shown on the screen or to parents. Only the cleaned text leaves the capture process, and it reaches the cloud only as any question does (a parent's help request in a mode that allows it, or a parent's explicit "Ask cloud AI").

**The reader.** Tesseract (`tesseract-ocr` with `tesseract-ocr-eng`, from the Raspberry Pi OS / Debian archive, signed by its apt keys) runs fully offline as `/usr/bin/tesseract stdin stdout -l eng`, inside the capture process's sandbox, which has no network at all (`PrivateNetwork=yes`, `RestrictAddressFamilies=AF_UNIX`, `IPAddressDeny=any`, and the firewall drops the capture account's traffic). Each run also gets an empty environment (one thread), `/` as its directory, no file writes (`RLIMIT_FSIZE` 0), no core dumps, 1 GiB of address space and 20 seconds of CPU; it is killed after 20 seconds, when its output passes 16 KiB, or when the capture process dies. The adapter is `crates/fambuddy-device/src/adapters/linux/ocr.rs`; the photo and its request are `application/services/capture/still.rs`; the agent's side is `application/services/reading.rs`.

**Installation.** `install-system --auto` installs `tesseract-ocr` and `tesseract-ocr-eng` (`apt-get install --no-install-recommends`) only where the hardware plan has a camera (the chosen USB webcam; on an upgrade without `--redetect`, the installed one), then checks that `tesseract --list-langs` lists `eng`. It writes `reading: true` to `agent.json` only when that worked; the summary has a "Reading:" line. A failed package install does not stop the installation: reading stays off and the summary says so; run the installer again. Android and iOS hosts do not read pages yet.

## Privacy

- Questions and answers stay on the Pi: the hub talks to the server over `127.0.0.1` only. The server's unit allows only `localhost` (`IPAddressDeny=any`, `IPAddressAllow=localhost`), and the FamBuddy firewall lets only the hub's account reach port 8095.
- The server prints nothing anywhere: its output goes to `/dev/null`, because questions are transcripts. The hub logs no questions or answers.
- The server runs as a transient dedicated account (`DynamicUser=yes`, `fambuddy-ai`) that can write nowhere, sees the model read-only, has no devices, capabilities or new privileges, a system-call filter, at most 1.5 GiB of memory and no swap, and a low CPU and I/O weight (`Nice=10`, `CPUWeight=20`) so speech and playback stay responsive.
- Nothing about on-device AI is sent to the family server; approval notices carry only ids and a kind.

## Licensing

On-device AI is a paid feature: `fambuddy.on_device_ai` ([Licenses](licensing.md)). The hub checks it when routing a question and again just before asking the model (`Hub::licensed`), so an expired license turns it off at once. Without it, the FamBuddy behaves as if it had no on-device AI: a child's question gets the fixed reply and waits for a parent, a parent's goes to the provider (local first) or is refused (local only). `DeviceSettings.local_ai` is true only when the hardware allows it, the device is licensed and the server answers its health check.

## Hardware and installation

The installer allows on-device AI with 4 GB of RAM or more (Pi 5 and Pi 4/400 with 4 GB or more; [support matrix](platform-build-deploy.md#support-matrix)). Where it does, and the release carries the server, `install-system --auto`:

1. downloads the model over HTTPS into `/var/lib/fambuddy-ai/models` before anything is stopped, keeps it only if its SHA-256 matches, and reuses it on later runs;
2. installs `fambuddy-ai.service`, the drop-in `fambuddy-ai.service.d/server.conf` with the build for this CPU, and `fambuddy-hub.service.d/local-ai.conf` (`FAMBUDDY_LOCAL_AI=http://127.0.0.1:8095`) together with the install or upgrade, so a failed upgrade rolls them back too;
3. enables and starts the service once the installation succeeded.

Smaller Pis never download the model or get the service. If the download fails or does not verify, the installation goes on without on-device AI and the summary says so; run the installer again later. Upgrades keep the setting (`local_ai` in `agent.json`) and the model; `--redetect` decides again from the hardware and stops and disables the service where it is no longer allowed. The signed updater refreshes an installed unit and restarts the service on the new build; it never downloads the model, so a Pi that should get on-device AI for the first time gets it when the one-command installer runs again.

## Benchmark figures

Measured on the owner's Raspberry Pi 5 (4 GB) with `scripts/bench/local-ai.sh` (PR #20): about 46 tokens/s prompt processing, 5.8 tokens/s generation, about 1 GiB of memory in use.

## Troubleshooting

- **Is it on?** The installer's summary has an "On-device AI" line. Parents see `DeviceSettings.local_ai`.
- **Service state:** `systemctl status fambuddy-ai.service`. It does not start without its model (`ConditionPathExists`).
- **Does it answer?** Only the hub's account may reach the port: `sudo -u fambuddy-hub curl -s http://127.0.0.1:8095/health` prints `{"status":"ok"}` once the model is loaded (it takes a few seconds after a start).
- **Model check:** `sha256sum /var/lib/fambuddy-ai/models/qwen2.5-1.5b-instruct-q4_k_m.gguf` must print the SHA-256 above. A mismatch: delete the file and run the installer again.
- **License:** `DeviceSettings.license.features` must list `fambuddy.on_device_ai`.
- **Every child's question gets the fixed reply:** one of the conditions under [When the on-device AI cannot answer](#when-the-on-device-ai-cannot-answer); a slow Pi that keeps hitting the 60-second budget is the usual one under load.
- **Turn it off:** pick "Cloud only" for parents' questions. A child's questions then always wait for a parent. To remove the service: `sudo systemctl disable --now fambuddy-ai.service`, then delete `/etc/systemd/system/fambuddy-ai.service*`, `/etc/systemd/system/fambuddy-hub.service.d/local-ai.conf` and `/var/lib/fambuddy-ai`, and restart the hub.
