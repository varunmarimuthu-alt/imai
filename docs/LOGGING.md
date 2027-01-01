<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Logging errors so they improve Imai

The owner asked for a detailed error log whose text helps improve the application. Every part
follows this page when it adds code that can fail.

## Where the logs are

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Imai\logs` |
| Linux | `$XDG_STATE_HOME/imai/logs`, else `~/.local/state/imai/logs` |

- `imai.YYYY-MM-DD.log`: everything at the `IMAI_LOG` level (default `info`), for reading.
  14 days kept.
- `errors.YYYY-MM-DD.jsonl`: warnings and errors only, one JSON object per line, and a start line
  for every run (version, OS, architecture). 90 days kept.
- `culling.YYYY-MM-DD.jsonl`: what Imai thought of each photo next to what the user decided; see
  below. 90 days kept.

Nothing is sent anywhere. To report a problem, the owner sends the `errors` file (or the lines
around the problem). **File → Open log folder** shows them.

## The culling log

Written when a folder is closed, and by *Open log folder* for the folder that is open; the last
lines of a file name are the ones that count. Each line is one JSON object:

| `op` | What |
| --- | --- |
| `session` | Version, system, processors, photos, decided and kept, the weights, and how long photos took to be on screen (`half`, `nine_of_ten`, `slowest`, in ms); whether culled `by_group` and with the `mouse`, how often a decision was `undone`, the `bursts` and the `burst_gap_s` they rest on, and `window`: frames drawn, how many took over 33 ms, the slowest |
| `photo` | For each decided photo: file name, `you` (pick or reject), score, sharpness, verdict, the eye, what the animal does, whether it was judged on the face, where face and animal are (fractions of the frame), rank in its moment, best in focus, camera and settings, whether a focus point was recorded and the RAW data could be read, the suggested and the confirmed name; `nth` in the order of deciding, `by` (`key`, `mouse`, or `group` for K), `looked_ms` on screen before the decision, whether it had the `star` then, which `burst` it belongs to, whether Imai had `suggested` it as the keeper, and how well it does for that (`could_be_suggested`, absent if not at all); `by` is `suggestion` when the suggestion was accepted |
| `model` | Which model runs where (graphics card or processor) |
| `scoring` | How many photos were measured, and ms for each |
| `learning` | Each time Imai learned from the decisions: how many, what share it is sure of (`covers`), how often it was right on those held back (`right`), and whether Autopick may use it (`ready`) |

What to look for: rejects with a high score and picks with a low one; moments in which the user
picked another frame than the best in focus (`star` false on a pick); bursts cut in two or run together; names that were corrected.

## What an error line must say

An error line answers: *what was Imai doing, on what, and what went wrong?* Use `tracing` with
these fields (leave out the ones that do not apply):

| Field | Meaning | Example |
| --- | --- | --- |
| `op` | The operation, short and stable, `snake_case` | `open`, `decode_preview`, `histogram`, `cull_copy`, `cull_xmp`, `cull_remove`, `cull_session`, `cull_output`, `import_copy`, `import_backup`, `back_up`, `ahead` |
| `file` | File **name** only, never the full path | `DSC_8172.NEF` |
| `format` | Format detected by imai-raw | `Nef`, `Cr3`, `Jpeg` |
| `camera` | Make and model | `NIKON Z 8` |
| `compression` | Raw compression, where known | `High Efficiency*` |
| `error` | The error's own text (`Display`) | `truncated JPEG at byte 1834` |
| `bytes` | File size, for size-related failures | `30697984` |
| `elapsed_ms` | For "too slow" warnings | `1840` |

The message itself is a plain sentence: *preview could not be decoded*, not *ERR_DECODE*.

```rust
tracing::error!(
    op = "decode_preview",
    file = %name,
    format = ?inspection.format,
    camera = %camera,
    error = %e,
    "preview could not be decoded"
);
```

Levels:

- `error`: Imai could not do what the user asked (a copy failed, a preview would not decode).
- `warn`: Imai worked around something (a file skipped, a histogram taken from the JPEG
  because the raw data could not be decoded, something slower than its target).
- `info` and below go to the readable log only.

## Never in a log

Full paths (they name the user's folders), GPS positions, serial numbers, API keys, pixel
data, or the text of a file. A skipped file logs its name and why, nothing more.

## How the log improves Imai

1. A problem shows up as a line with `op`, `format`, `camera` and `error`.
2. That is enough to rebuild the case: a fixture with the same structure, or the owner's
   file run through `imai-cli inspect`.
3. The fix lands with a test built from that case, so it cannot come back, and the camera or
   format joins the verified list.

Grouping a few weeks of `errors` files by `op`, `format` and `camera` also shows what fails
most, which decides what to fix first.
