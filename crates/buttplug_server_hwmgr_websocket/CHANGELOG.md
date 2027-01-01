# 13.0.1 (2027-01-01)

## Bugfixes

- Continue past `RecvError::Lagged` in `WebsocketServerHardware::subscribe` instead of terminating the listener task (`ec3c05a9`).
- Fix inverted parent/child `CancellationToken` in `WebsocketServerHardware::subscribe` so `unsubscribe` cancels the spawned listener task (`ec3c05a9`).
- Update `buttplug_server` and `buttplug_server_device_config` to 13.0.2.

# 13.0.0 (2026-12-29)

## Breaking Changes

- Update internal dependencies to `buttplug_core` 12.0.0, `buttplug_server` 13.0.0, and `buttplug_server_device_config` 13.0.0.

## Features

- Send explicit WebSocket `CloseFrame` status codes on disconnect (#550, `cbec5308`).

## Bugfixes

- Use an interval for the ping timer and emit disconnect on ping timeout (`40a5d1b9`).
- Flush queued replies to peer close frames (`2178697a`).

## Other

- Update external dependencies (`tokio` 1.55.1, `uuid` 1.30.0, `thiserror` 2.0.27, etc.).

# 12.0.0 (2026-09-18)

## Breaking Changes

- Rebuild public websocket manager connectors against the coordinated 12.x server and listen-address transport API.

# 11.0.0 (2026-07-28)

## Other

- Update buttplug crates to 11.0.0

# 10.0.4 (2026-06-01)

## Features

- Update internal Buttplug library dependencies

# 10.0.3 (2026-05-31)

## Features

- Add structured websocket port-in-use errors

## Bugfixes

- Fix async spawn macro usage

# 10.0.2 (2026-04-01)

## Features

- Migrate to new async_manager API

# 10.0.1 (2026-03-13)

## Features

- Update dependencies

# 10.0.0 (2026-01-31)

## Features

- Update dependencies

# 10.0.0-beta3 (2025-12-26)

## Features

- Update dependencies

# 10.0.0-beta1 (2025-10-12)

## Features

- Split hardware manager library into own crate
- That's it really, hardware managers didn't change much this revision

# Earlier Versions

- See [Buttplug Crate CHANGELOG.md](../buttplug/CHANGELOG.md)
