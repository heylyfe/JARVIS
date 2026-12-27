# Jarvis v0.3.12

Jarvis v0.3.12 stops a plain question from becoming a pending confirmation that blocks the next turn, and gives plain ways out of a pending confirmation. It includes all v0.3.11 changes.

## What changed for you

- **Plain questions never wait for confirmation:** Core now treats plain questions and answer requests as answers. It hides confirmation tools from the model for these inputs. If the small model still asks to control the screen, Core asks it again with no tools for a direct answer. This fixes the v0.3.11 fault where a question such as "How far away is the moon?" or a long question made the next push-to-talk turn say "JARVIS isn't ready".
- **A plain question clears an old pending confirmation:** If an earlier turn left a confirmation waiting, a plain question now answers and clears it.
- **No, cancel and stop clear a pending confirmation:** "no", "cancel", "stop", "never mind" and "forget it" clear a pending confirmation. "yes" and "deny" still approve or refuse a real pending action. Quick answers such as the time, a timer or the weather also clear a stale pending confirmation before they answer.
- **Measured on the published Linux zip:** With the real engine, real model, virtual ALSA and a fresh host for each turn, pending confirmations for plain questions fell from 77 of 100 turns to 0 of 100:

  | Input | Before (v0.3.11) | After (v0.3.12) |
  | --- | --- | --- |
  | Short question | 20/20 | 0/20 |
  | Long question | 11/20 | 0/20 |
  | Question starting at once | 6/20 | 0/20 |
  | Question after a timer | 20/20 | 0/20 |
  | Question after quiet hours | 20/20 | 0/20 |

- **Surrounding pending paths checked:** Pending confirmations were checked across a host restart, across quiet hours, across a timer firing and while an Echo job runs. On the fixed Linux build, a plain question answered and cleared the pending confirmation in each case, and the Echo job stayed open. No other real bug was found in these paths.
- **Tests:** New Core tests cover each reproduced input, an explicit action question that may still ask for confirmation, stale pending cleared by a plain question, "cancel"/"stop"/"no" clearing a pending confirmation, and the plain-answer retry.

## Still needs a hand test on a Windows PC

- Ask a short question, a long question, a question starting at once, a question after a timer, and a question after quiet hours with the v0.3.12 Windows zip. Confirm each answers and the next push-to-talk question answers too, not "JARVIS isn't ready".
- Make a real pending confirmation, then ask a plain question, or say "no", "cancel" or "stop". Confirm the pending confirmation clears and the question answers. Confirm "yes" still approves a real pending action and "deny" still refuses it.
- Retest the v0.3.11, v0.3.10, v0.3.9 and v0.3.8 items in [TESTING-WINDOWS.md](TESTING-WINDOWS.md).

## Files

- **Windows**: `Jarvis-v0.3.12-windows-x64.zip`
- **Linux**: `Jarvis-v0.3.12-linux-x64.zip` (no `fr-de.tzf`; English listening works with `en-ru-uk.tzf`)

Sizes and SHA-256 are listed in the GitHub release notes for v0.3.12.
