# Jarvis v0.3.13

Jarvis v0.3.13 makes clear screen requests reach Echo again, fixes a stale Echo task after Echo restarts or stops, and records the verification of the v0.3.12 plain-question routing fix. It includes all v0.3.12 changes.

## What changed for you

- **Clear screen requests reach Echo again:** A confirmed screen task now uses the desktop agent that the host is attached to. Before this fix, the host's built-in `screen_task` tool had no Echo port and answered with "Echo is not running; start it per-user yourself or configure --echo-executable, then retry" even while Echo was on. Core also now strips polite prefixes and routes simple `open <app>` requests to `screen_task`, and it no longer answers clear screen requests with "Say Echo first, or turn on Echo: do what I say, in Settings."
- **A stale Echo task no longer blocks the next screen request:** If Echo restarts or stops before the host reads the final task status, the next status poll returns "unknown task" or "Desktop Agent is not running". The host now marks that task stopped and stops polling it. Before this fix, the old running task blocked every later screen request with "Desktop Agent is already acting; cancel that task first" and could make "no", "cancel" or "stop" fail for another pending confirmation.
- **A stray yes or no no longer goes to the language model:** When no confirmation is pending, a standalone "yes", "no", "confirm" or "deny" now gets "There is nothing waiting for confirmation." Before this fix, the words reached the language model, which could answer "Desktop Agent is not running" or run a stray action. A second "confirm" after one was already used gets the same plain reply.
- **Verification of the v0.3.12 routing fix:** On the fixed Linux build with the real engine and model, virtual ALSA, Echo on and the headless Drive Echo client, 48 requests (24 voice, 24 typed) gave:

  | Kind | Result |
  | --- | --- |
  | Plain questions | 16/16 answered |
  | Action-log question | 1/1 answered |
  | Screen requests (direct or after yes) | 23/23 acted |
  | Requests that need yes/no first (remember) | 3/3 asked confirmation |
  | Refusals | 5/5 refused, no action |
  | Wrongly answered as plain text | 0 |
  | Wrongly asked for confirmation (plain questions) | 0 |
  | Errors | 0 |

  The matrix covered plain questions, "open notepad", "click help", "open my downloads folder", "type hello in search", "can you open notepad?", two-step requests, requests needing yes/deny first, refusals, and stopped Echo jobs. Some two-step headless screen tasks finished with Echo's `needs_input` outcome after sending commands; these are counted as acted in the table, not as completed.
- **Speed measured on the fixed Linux build:** 21 push-to-talk plain questions: median 1.65 s from end of speech to first spoken word, slowest 5.66 s (the first cold turn), fastest 0.22 s. 21 push-to-talk screen requests ("Echo, type hello in search", Drive, a fresh Echo client each turn): median 0.11 s from end of speech to first Echo action, slowest 0.45 s, fastest 0.09 s; all 21 completed.
- **Read audit of routing edge cases:** "Can you open notepad?" reaches Echo and acts. A plain question after a real pending action answers and clears that pending action. A typed or spoken "stop" while an Echo job runs interrupts it ("Desktop Agent task 1 stopped"). Quiet hours dimmed the pill and suppressed speech, and the timer fired and spoke its notice. The wake-word path was checked by reading the code only: a wake event goes through the same transcription and Core routing as push-to-talk; no wake reference audio or real microphone was available in the sandbox, so it remains a read-only guess.
- **Fault and short-clip checks:** All seven mic/speaker fault scenarios (input outage, speaker outage, flapping, device switch, mid-animation loss, timer ringing during loss, quiet-hours outage) recovered and answered. All 42 short-clip push-to-talk turns answered with no error pills or device errors.
- **90-minute soak:** 90-minute soak (5,403 s): 324 mixed turns (162 typed and 162 push-to-talk) all OK; 13 screen jobs all acted (11 completed, 2 finished `needs_input` after sending commands on the headless fixture); a 1-minute timer fired and spoke "Timer finished."; quiet hours dimmed the pill and suppressed speech; one planned host restart kept the same engine process and a post-restart PTT question answered; 0 stuck statuses and 0 turn errors. Host memory went from 66.9 MB to 87.2 MB (peak 93.2 MB); engine memory stayed at 1.64 GB (peak 1.641 GB). The only file growth was the engine log (+281,550 bytes); the config folder grew by 281,510 bytes.
- **Tests:** New host tests cover the attached desktop agent for screen tasks, clear screen requests going to Core instead of the Echo name hint, a task lost when Echo restarts or is not running, cancelling while Echo is down, bare confirmation words and a second "confirm" with nothing pending, and router tests for polite and plain app requests.

## Still needs a hand test on a Windows PC

- Retest clear screen requests with the v0.3.13 Windows zip and the real Echo client: "open notepad", "click help", "open my downloads folder", "type hello in search", and "can you open notepad?". Confirm each starts Echo or asks its confirmation and then acts, with no "Echo is not running; start it per-user yourself" and no "Say Echo first" reply while Echo is on.
- With Echo in Drive mode, start a screen task, stop or restart Echo, then make another screen request. Confirm the next request is accepted, not "Desktop Agent is already acting". Also stop Echo, create a pending confirmation, and say "no", "cancel" or "stop": confirm it clears.
- Retest the v0.3.12, v0.3.11, v0.3.10, v0.3.9 and v0.3.8 items in [TESTING-WINDOWS.md](TESTING-WINDOWS.md).

## Files

- **Windows**: `Jarvis-v0.3.13-windows-x64.zip`
- **Linux**: `Jarvis-v0.3.13-linux-x64.zip` (no `fr-de.tzf`; English listening works with `en-ru-uk.tzf`)

Sizes and SHA-256 are listed in the GitHub release notes for v0.3.13.
