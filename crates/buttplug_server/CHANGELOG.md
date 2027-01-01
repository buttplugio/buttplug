# 13.0.2 (2027-01-01)

## Features

- Add Velvet Rituals protocol support (`velvet`) using paced BLE writes with settling delays after Ember heat frames and Eclipse motor switches (#984, `48e4c1fb`, `4847773c`).
- Add Amorelie Joy battery level reporting by subscribing to `Rx` notifications, clamping levels to `0..=100`, and handling broadcast lag (#1052, `343aed43`).

## Bugfixes

- Add dedicated `KiirooV3` handler, fix Keon 2 battery reporting, clamp Launch/Kiiroo speed and position calculations, and share single-byte battery decoding while rejecting empty battery replies (#1049, `20243d57`, `023d341a`, `71d90be9`).
- Add shared hardware write pacer (`HardwareWritePacer`) to pace Keon 2 and Velvet writes, calculate speed after coalescing, cancel unsent motion on stop, deduplicate paced frames, preserve paced motor state across keepalives and scoped stops, and use idle battery reads instead of replaying paced motion (#1049, `41f4855e`, `4847773c`, `16833511`, `b2425944`).
- Keep device task alive when hardware event receivers lag (`RecvError::Lagged`) and prevent notifications from waking the outer select loop and resetting keepalive timers (`dc3bc54f`).
- Handle `RecvError::Lagged` in `fmachine`, `ossm`, `lovense`, `yiciyuan`, and `galaku`; exit `ossm_statereader` on disconnect/close, log write errors instead of unwrapping, and commit `last_state` only after setup writes succeed (`18a5a931`, `d1cd14af`).
- Bound battery reply reads with a single absolute deadline in `lovense`, `galaku`, and `yiciyuan` so dropped replies after lag or continuous non-matching notifications cannot hang reads indefinitely (`8e296c61`).
- Update `buttplug_server_device_config` to 13.0.2.

# 13.0.1 (2026-12-29)

## Bugfixes

- Restore dual-revision Lelo F1S V3 support for both SDK and Harmony hardware by parameterizing `LeloHarmony` TX endpoint writes (`TxVibrate` vs `Tx`) and aligning auth checks (#1036, `5bede507`).
- Fix Satisfyer model detection race by validating 4-byte non-zero model IDs and rejecting empty `RxBLEModel` reads instead of coercing to `"0"` (#1042, `606d7dfd`).
- Disconnect hardware and emit `InternalDeviceEvent::Disconnected` when device task keepalive writes fail so dead devices do not linger as connected (#1042, `606d7dfd`).
- Update `buttplug_server_device_config` to 13.0.1.

# 13.0.0 (2026-12-29)

## Breaking Changes

- Update `buttplug_core` to 12.0.0 and `buttplug_server_device_config` to 13.0.0.

## Features

- Add protocol support for Auxfun Mid Sex Machine (`fredorch-rotary`, #869), DG-Lab Civet and Opossum (#966, `3c98361b`, `c0db2de2`), TryFun Rock (`59c3c9b4`), VibesOnly (`68f8ce31`), Mizz Zee v4/v5 (`82dfee4f`), AAV Peristaltic Prostate Stimulator (`a9f567dc`), Arcwave Orbit (`2bfc8660`), Kaotik Labs (`d5010b3d`), We-Vibe Chorus Pro (`fdda49e1`), We-Vibe Wand 2 battery level (`71a03c26`), Kiiroo Julio (`6a98e40b`), Mononii Skullman (`eae5ae0e`), IntoYou Prostate Massager (`62e8403e`), Tingon M2 (`b5a38ec2`), and additional Utimi devices (`035ee4c0`).
- Switch Svakom Alex V2 to oscillator (#1016).
- Support restricting serial port scanning to configured concrete ports (#484, `28f76fd1`).

## Bugfixes

- Set subscribed sensor bit before spawning protocol listener task (#1032, `de0d9e20`).
- Clean up HoneyPlayBox keepalive task and re-enable protocol tests (#838, `ea2902fb`).
- Preserve Svakom Iker stop commands, send pulsator packets only on changes, bound VibesOnly auth retries with WASM-safe timers, and prevent duplicate DG-Lab Civet readings (`60c2ccba`, `c709a6d3`, `7d928dc2`, `15c2773d`).
- Guard arithmetic and avoid temporary allocation in We-Vibe Chorus Pro (`d11e8f74`).
- Restore decrypted battery reads for Galaku devices and decode Galaku Peach Air battery replies (#1010, `b1f992a2`, `76a7bb14`).
- Only read DG-Lab pressure from `0xD0` reports and guard waveform spawning when no outputs are available (#1002, `97b0ed24`, `40580934`).
- Fix Svakom Jordan thrust speed via master level command (`e7b549af`).
- Fix TryFun META2 inverted rotate direction (#979, `17829728`) and checksum overflow (`ac9a76aa`).

## Other

- Update external dependencies (`jsonschema` 0.68.0, `tokio` 1.55.1, `uuid` 1.30.0, `rand` 0.10.5, etc.).

# 12.0.2 (2026-10-03)

## Bugfixes

- Fix OSSM switching out of its current mode when sent a stop (zero value) command (#961).

# 12.0.1 (2026-09-27)

## Bugfixes

- `StopCmd`/`StopDeviceCmd` with a device index now only stops that device (and only the given feature when a feature index is set), instead of stopping every device.
- Fix legacy `LinearCmd` conversion sending every axis to feature 0 with the wrong message id.
- Fix Lovense rotation direction toggling on every negative speed command; direction is now tracked per device for BLE and Lovense Connect.
- Fix kGoal Boost sensor subscriptions ending when notifications arrive faster than they are consumed.
- Update buttplug_core for event stream lag handling.

# 12.0.0 (2026-09-18)

## Breaking Changes

- Public hardware connector and specializer traits now use the coordinated 12.x device-config protocol identities; rebuild implementations against the SDL gamepad specifier and updated serialized config.

## Bugfixes

- Battery level replies to v2 clients convert directly from the v4 input reading instead of routing through v3 (which required a v3 SensorReadCmd request context a v2 client never sends); previously the reply conversion always failed and the v2 client's BatteryLevelCmd never resolved.
- Fix missing Anello motor
- Fix Lelo F1S V3 protocol matching
- Fix Kiiroo keepalives
- Fix Handy motion

# 11.0.0 (2026-07-28)

## Features

- Device manager and device tasks are owned and joined at shutdown; shutdown is single-flight and ordered (close to new work, stop scanning, stop devices, disconnect, cancel, join)
- Add device support: F-Machine Alpha, Kiiroo Keon 2 and Spot 2, Lovense Fizz, Umove, Vibio, Yiciyuan YCY-FJB-01 and YCY-FJB-02, JoyHub Martino III, Jason, MutantX, and Marino, Svakom Emma Neo, Fatima Pro, and Klitty, Lelo Surfer Originals, and OSSM positional control

## Bugfixes

- Stop commands flush pending batches and resolve only once the stop write reaches hardware (bounded by a write-ack timeout)
- A device disconnect error during shutdown no longer skips remaining disconnects or task teardown
- Stalled device bring-up is cancellable and cannot hang shutdown
- Preserve disconnect event ordering and suppress stale disconnect events on device index collision
- Replace the ping timer Drop-spawn hack with direct cancellation
- Preserve TCode position magnitude width
- Reduce Satisfyer keepalive interval to keep devices connected
- Migrate updated AES-ECB crypto APIs for Fluffer, HoneyPlaybox, VibCrafter, and Vibio

# 10.0.4 (2026-06-01)

## Features

- Update to device configuration v10.1.1 with additional device support

## Bugfixes

- Add new JoyHub Rosella 2 and Svakom Pulse Lite Neo identifiers
- Add heater support to JoyHub Thermos

# 10.0.3 (2026-05-31)

## Features

- Add output observation streams for emitted device commands
- Add simulated hardware manager, protocol handler, and runtime simulated device configuration
- Add Utimi protocol support
- Device protocol support
  - JoyHub Valora (J-Volt)
  - JoyHub Rowdy
  - Utimi KnotVibe ThrustMaster
  - Additional Lelo, HoneyPlayBox, and Lovense devices

## Bugfixes

- Fix Lovense stroker stop handling and battery timeout behaviour
- Fix legacy output vector feature bounds checks
- Fix several device protocol command paths and compiler warnings

# 10.0.2 (2026-04-01)

## Features

- Migrate to new async_manager API
- Device protocol support
  - Various JoyHub devices
  - TryFun Rock
  - MyMuse Link Plus

## Bugfixes

- Fix V0/V1 protocol client errors for testing
- Fix Scanning state machine getting stuck, stopping rediscovery of disconnected devices
- Fix message ID generation for DeviceListV4 message

# 10.0.1 (2026-03-13)

## Features

- Update dependencies
- Device updates
  - Add battery reading for WeVibe
- Device protocol support
  - HoneyPlayBox devices
  - Various JoyHub devices
- Expose "needs_keepalive" to engine to minimize mobile wakelocks

# 10.0.0 (2026-01-31)

## Features

- Lots of Cleanup
  - Remove buttplug_derive proc macros
  - Rebuild device system to use 3 fewer long-running tasks
  - Start reworking server systems into a state machine architecture
    - This will continue post v10, we just need to ship right now
- Device Updates
  - Add temperature/LED support for joyhub devices
  - Fix svakom devices
- Fixes for Buttplug v4 Spec finalization
  - StopAllDevices/StopDeviceCmd -> StopCmd
  - PositionWithDuration -> HwPositionWithDuration

# 10.0.0-beta4 (2025-12-29)

## Features

- Update name of Input property fields for DeviceList
  - This will be a breaking change between beta3 and beta4

## Bugfixes

- Actually check outgoing messages against JSON schema

# 10.0.0-beta3 (2025-12-26)

## Features

- Implement explicit feature indexes for device configs
  - This will be a breaking change between beta2 and beta3
- Added device support
  - The Handy 2 Pro
  - The Oh!
  - Adorime Pink Touch
  - WeVibe Sync O
  - JoyHub Torque
  - JoyHub Mighty
  - JoyHub Violet Gale
  - Vorze Omorfi  
  - Sensee Markel
  - Easylive Gamer
  - New(?) Nobra Controllers
  - Fluffer devices (new MotorBunnys)
  - Adorime Cock Ring
- Update dependencies

## Bugfixes

- Simplify joyhub impls using feature indexes
- Fix Oscillation Range impl for Lovense Solace Pro
- Actually implement InputCmd :|

# 10.0.0-beta2 (2025-10-18)

## Features

- Change heater type to temperature

# 10.0.0-beta1 (2025-10-12)

## Features

- Added Device Support:
  - Fredorch F2S1 (Updated controls algorithm)
  - Kiiroo PleasureDrive, Powershot
  - Hismith/Sinloli Piupiu (lube injector)
  - Sinloli Aston
  - Joyhub Persues, Divers, Peachy
  - Various Sexverse devices
  - Lovemazer devices
  - Duopeak Saphette
  - Adorime Penis Helmet Vibrator, Chastity Cage, Backy
  - Qingnan devices
  - Hannibal Kona
  - Pink Punch Peacaron
- Server split into its own crate
- Updated messages for v4
- Deprecated Messages from v0-v3 now only exist in the server, since they're only needed for
  backward compat.
- Completely rewrote the message conversion system for backward compat

# Earlier Versions

- See [Buttplug Crate CHANGELOG.md](../buttplug/CHANGELOG.md)
