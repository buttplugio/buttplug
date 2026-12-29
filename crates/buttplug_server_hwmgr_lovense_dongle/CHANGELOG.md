# 13.0.0 (2026-12-29)

## Breaking Changes

- Update internal dependencies to `buttplug_core` 12.0.0, `buttplug_server` 13.0.0, and `buttplug_server_device_config` 13.0.0.

## Other

- Update external dependencies (`tokio` 1.55.1, `uuid` 1.30.0, `thiserror` 2.0.27, etc.).

# 12.0.1 (2026-09-19)

## Bugfixes

- Remove the macOS hidapi dependency because the manager is no longer built on macOS alongside SDL's bundled hidapi.

# 12.0.0 (2026-09-18)

## Breaking Changes

- Rebuild public manager and connector integrations against the coordinated 12.x server and device-config contracts; this does not remove the Lovense dongle's internal hidapi support.

# 11.0.0 (2026-07-28)

## Other

- Update buttplug crates to 11.0.0

# 10.0.4 (2026-06-01)

## Features

- Update internal Buttplug library dependencies

# 10.0.3 (2026-05-31)

## Bugfixes

- Defer HID API initialization until scanning starts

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
