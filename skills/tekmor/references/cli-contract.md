# Tekmor CLI Contract (Schema v1)

## Single-Shot Envelope (`--json`)

Stdout emits exactly one JSON object:

```json
{
  "schemaVersion": 1,
  "ok": true,
  "command": "project.build",
  "data": {},
  "error": null
}
```

On failure:

```json
{
  "schemaVersion": 1,
  "ok": false,
  "command": "flash.write",
  "data": null,
  "error": {
    "code": "reset_unconfirmed",
    "message": "Firmware was verified, but MCU reset could not be confirmed.",
    "flashProgress": {
      "write": "verified",
      "reset": "unconfirmed"
    }
  }
}
```

Even invalid CLI arguments emit a valid schema v1 JSON error (`error.code = "invalid_args"`, exit code `2`) when `--json` or `--jsonl` is present.

## Streaming Events (`--jsonl`)

Each stdout line is a standalone JSON object with `schemaVersion: 1` and `event`:

| `event` | Payload |
| --- | --- |
| `stage` | `{ "stage": "..." }` |
| `log` | `{ "text": "..." }` |
| `diagnostic` | `{ "path": "...", "line": 42, "column": 5, "raw": "..." }` |
| `presets` | `{ "names": [...], "selected": "..." \| null }` |
| `targets` | `{ "names": [...], "selected": "..." \| null }` |
| `artifact` | `{ "path": "...", "flashBytes": ..., "flashCapacity": ... }` |
| `chip` | `{ "connection": {...}, "chip": { "id": "0x410", "name": "...", "flashBytes": 65536, ... } }` |
| `progress` | `{ "write": "notStarted" \| "unknown" \| "verified", "reset": "notAttempted" \| "unconfirmed" \| "confirmed" }` |
| `rx` | `{ "tsMs": 123, "format": "text" \| "hex", "data": "..." }` |
| `tx` | `{ "tsMs": 123, "format": "text" \| "hex", "data": "...", "bytes": 4 }` |
| `result` | Final envelope (`ok`, `command`, `data`, `error`) |

In single-shot `--json` mode, `serial monitor` includes `"output"` (bounded to 1 MiB) and `"truncated"` in `data`.

## Exit Codes

| Exit Code | `error.code` | Meaning & Recommended Action |
| --- | --- | --- |
| `0` | — | Success (including serial reaching `--duration`, `--lines`, `--bytes`, or `--until`). |
| `1` | `tool_failed`, `io` | Subprocess failure or I/O error. Inspect `error.message` and logs. |
| `2` | `invalid_args`, `invalid_config`, `missing_bin_address` | Fix flags/config, or supply `--addr 0x...` for raw `.bin`. |
| `3` | `device_not_found`, `device_ambiguous`, `tools_missing` | Run `tekmor devices list`, disambiguate with `--probe-sn`/`--dfu-sn`/`--port`/`--usb-sn`, or run `tekmor tools install`. |
| `4` | `confirm_required` | Inspect `data.chip` / run `tekmor flash identify`, then rerun with `--expect-chip-id 0x...` (or `--yes`). |
| `5` | `port_busy`, `toolchain_busy` | Release the serial port (e.g. in Tekmor GUI) or wait for the concurrent toolchain operation to finish. |
| `6` | `target_changed` | Connected chip or probe no longer matches `--expect-*` or the confirmed snapshot. Stop and re-identify. |
| `7` | `reset_unconfirmed`, `flash_unknown` | Inspect `error.flashProgress`. If `write == "verified"`, do not blindly reflash; run `tekmor flash reset` (SWD) or power-cycle. |
| `124` | `timeout` | Subprocess or serial `--until` timed out. |
| `130` | `cancelled` | Interrupted via SIGINT / Ctrl-C. |

## Safety Invariants

- Do not assume a chip identity; always identify before standalone `flash write` or `flash erase`.
- Raw `.bin` files always require a 32-bit `--addr 0x...`.
- Tekmor never modifies the imported project's `CMakeLists.txt` or preset files.
- Error codes are language-independent; `--lang en|zh-Hans|system` only affects human-readable `error.message`.
