---
name: ochetos
description: Build, configure, flash, reset, erase, dump, inspect option bytes, monitor serial ports, and manage STM32 toolchains via the `ochetos` CLI (STM32CubeCLI). Use for STM32 CMake projects, ELF/HEX/BIN images, ST-LINK SWD, USB DFU, UART bootloader, or serial monitoring on macOS and Windows.
---

# Ochetos CLI

Prefer `--json` (compact single-shot, omits nulls/empty fields, adds bounded `logTail` on non-diagnostic failures). Use `-q --jsonl` only when live stage/diagnostic/rx events are needed. Always check `ok`, `error.code`, and exit code. Contract: [cli-contract.md](references/cli-contract.md).

## Discovery

```bash
ochetos status [--project <dir>] [--verbose] --json
```

One call returns version, toolchain readiness (`tools`), connected `devices`, and optional read-only `presets`. Missing tools: `ochetos tools install --json`. On exit `3` (`device_ambiguous`), reuse `data.candidates` with `--probe-sn`/`--dfu-sn`/`--port`/`--usb-sn`.

## Build (Read-Only on Project)

`--project` defaults to cwd; Ochetos builds in its isolated cache and never edits CMake/preset files.

```bash
ochetos project inspect --json
ochetos project build [--preset <name>] [--target <name>] --json
```

Errors return deduplicated (max 25) `data.diagnostics` (`path`, `line`, `column?`, `message`).

## Flash & Target Ops

Pass `--expect-chip-id 0x...` directly when known; otherwise run `flash identify` or read `data.chip` from exit `4` (`confirm_required`):

```bash
ochetos flash identify --method swd --probe-sn <SN> --json
ochetos flash write --file <path.elf|hex|bin> [--addr 0x08000000] --method swd --probe-sn <SN> \
  --expect-chip-id 0x410 [--expect-flash-kib 64] [--expect-probe-sn <SN>] \
  [--monitor-duration 2s | --monitor-until "READY"] [--monitor-port <port>] [--monitor-baud 115200] --json
ochetos project run [--preset <name>] [--target <name>] --expect-chip-id 0x410 [--monitor-duration 2s] --json
ochetos flash reset --method swd --probe-sn <SN> --json
ochetos flash erase --method swd --probe-sn <SN> --expect-chip-id 0x410 --json
ochetos flash dump --output backup.bin --method swd --probe-sn <SN> --json
ochetos flash option-bytes --method swd --probe-sn <SN> [--rdp-only | --verbose] --json
```

- Raw `.bin` always requires 32-bit `--addr 0x...`.
- `flash write`, `project run`, and `flash erase` refuse non-interactive writes without `--expect-chip-id` or `--yes` (exit `4`). Prefer `--expect-chip-id`.
- On exit `7` (`reset_unconfirmed` / `flash_unknown`), inspect `error.flashProgress`: if `write == "verified"`, run `ochetos flash reset` (SWD) or power-cycle instead of reflashing.
- Post-flash `--monitor-*` on SWD opens the port before flashing so trailing reset boot logs land in `data.serial`.

## Serial Monitor

Always pass a stop flag (`--duration`, `--lines`, `--bytes`, `--until`, `--until-regex`). `--json` `output` caps at 64 KiB (`--max-bytes` overrides).

```bash
ochetos serial monitor --port <COM3|/dev/cu.xxx> --baud 115200 --duration 3s --json
ochetos serial monitor --port <port> --baud 115200 --reset [--probe-sn <SN>] --until "READY" --duration 5s --json
ochetos serial monitor --port <port> --baud 115200 --send "PING" --line-ending crlf --until "PONG" --duration 5s --json
ochetos serial send --port <port> --baud 115200 --hex "01 02 FF" --json
```

Exit `5` (`port_busy`): another process holds the port.

## Passthrough

```bash
ochetos cube -- --json bundle list
ochetos exec -- arm-none-eabi-size build/app.elf
ochetos tools env --format shell
```
