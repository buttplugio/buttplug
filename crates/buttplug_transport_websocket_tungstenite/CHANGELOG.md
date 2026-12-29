# 13.0.0 (2026-12-29)

## Breaking Changes

- Update `buttplug_core` dependency to 12.0.0.

## Features

- Send explicit WebSocket `CloseFrame` status codes on disconnect (#550, `cbec5308`).

## Bugfixes

- Use an interval for the ping timer and emit disconnect on ping timeout (`40a5d1b9`).
- Flush queued replies to peer close frames (`2178697a`).

## Other

- Update external dependencies (`jsonschema` 0.68.0, `rustls` 0.23.49, `tokio` 1.55.1, `uuid` 1.30.0, etc.).

# 12.0.0 (2026-09-18)

## Breaking Changes

- Update websocket server builders and consumers to the listen-address API; the former interface/port construction methods and error shape are no longer available.

## Other

- Update Buttplug core dependencies to the coordinated 11.0.1/12.x release lines.

# 11.0.0 (2026-07-28)

## Other

- Update buttplug crates to 11.0.0

# 10.0.3 (2026-05-31)

## Features

- Add structured websocket port-in-use errors

# 10.0.2 (2026-04-01)

## Features

- Migrate to new async_manager API

# 10.0.1 (2026-03-13)

## Features

- Update dependencies

# 10.0.0 (2026-01-31)

## Features

- Update dependencies

# 10.0.0-beta1 (2025-10-12)

## Features

- Split websocket connection manager library into own crate
- That's it really, connectors didn't change much this revision

# Earlier Versions

- See [Buttplug Crate CHANGELOG.md](../buttplug/CHANGELOG.md)
