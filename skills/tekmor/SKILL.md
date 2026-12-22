---
name: tekmor
description: Build, configure, flash, reset, erase, dump, inspect option bytes, monitor serial ports, and manage STM32 toolchains using the unified `tekmor` CLI backed by STM32CubeCLI. Use when working with STM32 CMake firmware projects, ELF/HEX/BIN images, ST-LINK SWD, USB DFU, UART bootloader, or serial monitors on macOS and Windows.
---

# Tekmor CLI

Use `tekmor` with `--json` (single-shot) or `--jsonl` (streaming events) so stdout stays machine-readable. Always check `ok`, `error.code`, and the process exit code. See [cli-contract.md](references/cli-contract.md) for the schema v1 envelope and full exit-code table.

## Prerequisites & Discovery

1. Check toolchains and binary path:
   ```bash
   tekmor --version
   tekmor tools status --json
   ```
   Install missing managed tools (STM32CubeCLI, cmake, ninja, gnu-tools-for-stm32, programmer):
   ```bash
   tekmor tools install --jsonl
   ```
2. Discover connected serial ports, ST-LINK probes, and USB DFU devices:
   ```bash
   tekmor devices list --json
   ```
   When multiple probes/DFU/ports exist, always pass `--probe-sn`, `--dfu-sn`, `--port`, or `--usb-sn`. Never guess among ambiguous targets.

## Build Workflow (Read-Only on Project)

Tekmor builds in its isolated cache and never modifies `CMakeLists.txt` or preset files.

```bash
tekmor project presets --project <dir> --json
tekmor project inspect --project <dir> --json
tekmor project build --project <dir> [--preset <name>] [--target <name>] --jsonl
```

Parse compiler/linker/CMake failures from `diagnostic` events (`path`, `line`, `column`, `raw`).

## Flash Workflow (Always Identify Before Destructive Ops)

1. Identify the target chip first:
   ```bash
   tekmor flash identify --method swd --probe-sn <SN> --json
   ```
2. Confirm chip ID, Flash size, and probe SN, then flash with `--expect-chip-id`:
   ```bash
   tekmor flash write --file <path.elf|hex|bin> [--addr 0x08000000] \
     --method swd --probe-sn <SN> \
     --expect-chip-id 0x410 [--expect-flash-kib 64] [--expect-probe-sn <SN>] \
     --jsonl
   ```
   - Raw `.bin` files **always** require an explicit 32-bit `--addr 0x...`.
   - `flash write` and `flash erase` refuse to run non-interactively without `--expect-chip-id` or `--yes` (exit code `4`, `confirm_required`).
   - Prefer `--expect-chip-id` over `--yes`.
   - If exit code is `7` (`reset_unconfirmed` or `flash_unknown`), **inspect `error.flashProgress` before retrying**. If `write == "verified"` and `reset == "unconfirmed"`, run `tekmor flash reset` (SWD) or instruct a power cycle instead of blindly reflashing.

Other target commands:

```bash
tekmor project run --project <dir> <build flags> <target flags> --expect-chip-id 0x410 --jsonl
tekmor flash reset --method swd --probe-sn <SN> --json
tekmor flash erase --method swd --probe-sn <SN> --expect-chip-id 0x410 --json
tekmor flash dump --output backup.bin --method swd --probe-sn <SN> --json
tekmor flash option-bytes --method swd --probe-sn <SN> --json
```

## Non-Interactive Serial Monitor

Always pass a stop condition (`--duration`, `--lines`, `--bytes`, or `--until` / `--until-regex`) so the command terminates cleanly and releases the exclusive OS serial lock.

```bash
# Listen for 3 seconds as JSONL
tekmor serial monitor --port <COM3|/dev/cu.xxx> --baud 115200 --duration 3s --jsonl

# Request-response in one exclusive open (avoids dropping fast replies)
tekmor serial monitor --port <port> --baud 115200 \
  --send "PING" --line-ending crlf --until "PONG" --duration 5s --jsonl

# One-shot send
tekmor serial send --port <port> --baud 115200 --hex "01 02 FF" --json
```

If exit code is `5` (`port_busy`), another process (such as the Tekmor GUI) holds the port. Disconnect it first.

## Raw Toolchain Passthrough

```bash
# Run CubeCLI directly with managed CUBE_* paths
tekmor cube -- --json bundle list

# Run cmake, ninja, arm-none-eabi-objdump, arm-none-eabi-size, etc. inside Tekmor's managed environment
tekmor exec -- arm-none-eabi-size build/app.elf

# Export environment additions for shell scripts
tekmor tools env --format shell
```
