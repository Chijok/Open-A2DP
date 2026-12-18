# Contributing to OpenA2DP

Contributions are welcome — especially new codec encoders, headphone compatibility reports, and Windows driver/service improvements.

## Clean-Room Policy

OpenA2DP is a clean-room Apache-2.0 project. Do **not** submit decompiled, disassembled, or copied code from proprietary Bluetooth drivers or incompatible licenses. Third-party open-source codec libraries must be cleanly isolated inside `crates/a2dp-codecs/` with clear license attribution in `NOTICE`.

## Reporting a New Headphone Model

1. Connect your headphones with `a2dp-service` running.
2. Grab the codec discovery lines from `%APPDATA%\OpenA2DP\service.log`:
   ```powershell
   Get-Content "$env:APPDATA\OpenA2DP\service.log" -Tail 40
   ```
3. Open a **Headphone Support** issue with the model name, discovered SEIDs/codecs, and whether Multipoint and AVRCP work.

## Development Workflow

1. Fork the repository and create a feature branch.
2. Run `cargo check --workspace` and `cargo test --workspace` before opening a PR.
3. For kernel driver changes (`driver/` or `audio-driver/`), test on Windows 11 x64 with Test Signing enabled and verify clean install/uninstall and sleep/wake behavior.
