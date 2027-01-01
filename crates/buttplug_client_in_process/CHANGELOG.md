# 13.0.2 (2027-01-01)

## Bugfixes

- Update `buttplug_server`, `buttplug_server_device_config`, and `buttplug_server_hwmgr_btleplug` to 13.0.2 and `buttplug_server_hwmgr_websocket` to 13.0.1 for device config v5.101, Kiiroo/Keon 2 fixes and BLE write pacing (#1049), Velvet Rituals support (#984), Amorelie Joy battery support (#1052), hardware event lag/battery deadline/OSSM disconnect fixes, and WebSocket subscription lag/unsubscribe fixes.

# 13.0.1 (2026-12-29)

## Bugfixes

- Update `buttplug_server`, `buttplug_server_device_config`, and `buttplug_server_hwmgr_btleplug` to 13.0.1 for null user-config identifier handling (#1045), Lelo F1S V3 dual-revision support (#1036), Satisfyer detection/keepalive disconnect fixes (#1042), and Linux/BlueZ reconnects (#1044).

# 13.0.0 (2026-12-29)

## Breaking Changes

- Update internal dependencies to `buttplug_core` 12.0.0, `buttplug_client` 12.0.0, and the 13.0.0 server/hwmgr release line.

## Features

- Wire serial port manager configuration so serial ports are only scanned when concrete ports are configured (#484, `28f76fd1`).

## Other

- Update external dependencies (`tokio` 1.55.1, `thiserror` 2.0.27, etc.).

# 12.0.4 (2026-10-03)

## Bugfixes

- Update buttplug_server for the OSSM stop command mode switch fix (#961).
- Update buttplug_server_hwmgr_btleplug for btleplug 0.13.4, fixing missed device discovery on some Windows Bluetooth adapters.

# 12.0.3 (2026-09-27)

## Bugfixes

- Update buttplug_core, buttplug_server, buttplug_server_device_config, and buttplug_server_hwmgr_btleplug for StopCmd routing, Lovense rotation, event stream lag, and btleplug 0.13.3 fixes.

# 12.0.2 (2026-09-20)

## Bugfixes

- Update btleplug to fix leak in windows when de/allocating adapters constantly

# 12.0.1 (2026-09-19)

## Bugfixes

- Gate the Lovense HID dongle manager to Windows and Linux so macOS builds do not link SDL's bundled hidapi against the dongle manager's hidapi symbols.

# 12.0.0 (2026-09-18)

## Breaking Changes

- Remove the public `xinput-manager` feature and standalone XInput manager dependency; migrate consumers to `sdl-gamepad-manager`.
- Add SDL gamepad to the default feature set, so default builds register SDL3 gamepads instead of XInput hardware.
- The in-process client now uses the coordinated 12.x server, device-config, and manager contracts.


# 11.0.0 (2026-07-28)

## Other

- Update buttplug crates to 11.0.0

# 10.0.4 (2026-06-01)

## Features

- Update internal Buttplug library dependencies

# 10.0.3 (2026-05-31)

## Features

- Update internal Buttplug library dependencies

# 10.0.2 (2026-04-01)

## Features

- Update to new async_manager spawn macros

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

- In-process client moved to its own crate, mostly because of the dependency complexity

# Earlier Versions

- See [Buttplug Crate CHANGELOG.md](../buttplug/CHANGELOG.md)
