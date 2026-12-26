# Ochetos CLI Contract (Schema v1)

Compact JSON: `null` fields, empty arrays, and defaults (`isUsb: false`, `applicationStarted: false`, `truncated: false`, `txBytes: 0`, `error` on success, empty `data` on failure) are omitted.

## Envelope (`--json`)

- Success: `{"schemaVersion":1,"ok":true,"command":"...","data":{...}}`
- Failure: `{"schemaVersion":1,"ok":false,"command":"...","error":{"code":"...","message":"...","flashProgress"?:{...}},"data"?:{...}}`

Invalid flags still emit schema v1 JSON (`error.code = "invalid_args"`, exit `2`). When `tool_failed`/`flash_unknown`/`reset_unconfirmed`/`timeout`/`io` lacks diagnostics, `--json` (and `-q --jsonl`) attaches `data.logTail` (≤30 lines / 4 KiB).

## Events (`--jsonl`)

Intermediate lines omit `schemaVersion`; only terminal `event: "result"` includes `"schemaVersion": 1`. `-q` drops `log` events while keeping structured events. Already-emitted fields (`presets`, `targets`, `chip`, `progress`, `diagnostics`, un-quieted `cube`/`exec` streams) are omitted from `result.data`.

| `event` | Payload |
| --- | --- |
| `stage` | `{stage}` |
| `log` | `{text, stream?}` (`stream`: `stdout`\|`stderr` on `cube`/`exec`) |
| `diagnostic` | `{path, line, column?, message}` (deduped, max 25; overflow in `result.data.omittedDiagnostics`) |
| `presets` / `targets` | `{names, selected?}` |
| `artifact` | `{path, flashBytes?, flashCapacity?}` |
| `chip` | `{connection, chip}` (once per target) |
| `progress` | `{write, reset}` (`notStarted`\|`unknown`\|`verified`, `notAttempted`\|`unconfirmed`\|`confirmed`) |
| `rx` | `{tsMs, data}` (coalesced by `\n` or ~50 ms / 1 KiB) |
| `tx` | `{tsMs, data, bytes}` |
| `result` | Terminal envelope (`schemaVersion`, `event`, `ok`, `command`, `data`?, `error`?) |

## Payload Shapes

- `chip`: `{id, name?, flashKiB?|flashBytes?, revision?, bootloader?, voltage?, probeSerialNumber?}` (`probeSerialNumber` omitted when matching `connection.device.serialNumber`).
- `devices`: `{swd?, dfu?, serial?}` (probes/DFU: `{label, serialNumber?}`; serial: `{id, label?, isUsb?, productName?, usbIdentity?}`).
- `tools`: `{buildReady, programmerReady, buildIssue?, programmerIssue?, obsoleteCount?}` (`--verbose` adds bundle arrays).
- `optionBytes`: `{rdpLevel, rdpValue?, entries?: [{name, value, description?}]}` (`--rdp-only` omits `entries`; `--verbose` adds `description`).
- `serial`: `{port, rxBytes, txBytes?, lines, stopReason, output?, truncated?}` (64 KiB cap; `--max-bytes` overrides).

## Exit Codes

| Exit | `error.code` | Action |
| --- | --- | --- |
| `0` | — | Success (incl. serial stop reached). |
| `1` | `tool_failed`, `io` | Check `error.message` and `data.logTail`/`diagnostics`. |
| `2` | `invalid_args`, `invalid_config`, `missing_bin_address` | Fix flags/config or pass `--addr 0x...` for `.bin`. |
| `3` | `device_not_found`, `device_ambiguous`, `tools_missing` | Use `data.candidates` or run `ochetos tools install`. |
| `4` | `confirm_required` | Read `chip` and rerun with `--expect-chip-id 0x...` (or `--yes`). |
| `5` | `port_busy`, `toolchain_busy` | Release port or wait for active toolchain op. |
| `6` | `target_changed` | Chip/probe mismatch; re-identify. |
| `7` | `reset_unconfirmed`, `flash_unknown` | Check `error.flashProgress`; if `write == "verified"`, run `flash reset` or power-cycle. |
| `124` | `timeout` | Subprocess or serial `--until` timed out. |
| `130` | `cancelled` | SIGINT / Ctrl-C. |

## Safety

- Identify and confirm before standalone `flash write`, `project run`, or `flash erase`.
- Raw `.bin` requires 32-bit `--addr 0x...`.
- Project `CMakeLists.txt` and preset files remain read-only.
- Error codes are locale-independent; `--lang` only affects `error.message`.
