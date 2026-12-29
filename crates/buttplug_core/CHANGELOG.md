# 12.0.0 (2026-12-29)

## Breaking Changes

- `InputTypeReading::Pressure` now carries `InputValue<i32>` instead of `InputValue<u32>` to support negative pressure readings (#966, `3c98361b`, `60c2ccba`). Rust callers that construct or consume pressure readings should use signed values.
- `SmallVecEnumMap` now wraps `smallvec::SmallVec<V, N>` (`smallvec` 2.0.0; requires Rust 1.100+).

## Other

- Update external dependencies (`jsonschema` 0.68.0, `smallvec` 2.0.0, `tokio` 1.55.1, `thiserror` 2.0.27, `getrandom` 0.4.4 `wasm_js` unification for `wasm32`).

# 11.0.2 (2026-09-27)

## Bugfixes

- Broadcast-backed event streams no longer end when a receiver lags; lagged messages are dropped with a warning and the stream only ends when the channel closes.

# 11.0.1 (2026-09-18)

## Other

- Patch release for the coordinated workspace dependency update; the core public contract remains compatible.

# 11.0.0 (2026-07-28)

## Breaking Changes

- `AsyncManager::spawn` now returns a `TaskCompletion` handle instead of discarding the runtime join handle. Custom `AsyncManager` implementations must return a completion handle after accepting a task, and must not synchronously drive the submitted future during submission. The `spawn!` macro remains fire-and-forget by explicitly detaching its completion.

## Features

- Add owner-local named `TaskGroup`: atomic close/spawn reservation, coordinated cancellation, panic-safe join, and shared repeatable shutdown
- Add the v4 `Disconnect` client message

# 10.0.3 (2026-05-31)

## Features

- Add structured connector and transport error support
- Improve device feature range and serialization helpers

## Bugfixes

- Fix `sleep` exports for WASM builds without Tokio runtime support
- Fix legacy output vector feature bounds checks
- Use `thiserror` for error display handling

# 10.0.2 (2026-04-01)

## Features

- Rebuild asyncmanager to actually be extensible
  - Allows wacky motherfuckers who think this library should build for ESP32s to actually make that happen
    - Thanks wacky motherfucker I mean @jsmnbom

## Bugfixes

- Don't require DeviceListV4 to have a non-system id, can now be both
- Fix JSON schema for v0 messages (so tests actually work!)

# 10.0.1 (2026-03-13)

## Features

- Update dependencies

# 10.0.0 (2026-01-31)

## Features

- Lots of cleanup
  - Remove buttplug_derive, add more boilerplate derives but no more proc macros
  - Other general macro cleanup
  - Various message renames for the final v4 spec
    - StopAllDevices/StopDeviceCmd -> StopCmd
    - PositionWithDuration -> HwPositionWithDuration

# 10.0.0-beta4 (2025-12-29)

## Features

- Update name of Input property fields for DeviceList

## Bugfixes

- Actually check outgoing messages against JSON schema

# 10.0.0-beta3 (2025-12-26)

## Features

- Update dependencies
- Update names of Output property fields for DeviceList

# 10.0.0-beta2 (2025-10-18)

## Features

- Change heater type to temperature

# 10.0.0-beta1 (2025-10-12)

## Features

- Core split into its own crate
- Updated messages for v4
- Core now only contains messages valid for the current version of the Buttplug Spec
- JSON Message schema now built on program build, since if that doesn't build, neither will the rest
  of the library

  # Earlier Versions

- See [Buttplug Crate CHANGELOG.md](../buttplug/CHANGELOG.md)
