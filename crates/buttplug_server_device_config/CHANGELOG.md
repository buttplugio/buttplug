# 13.0.2 (2027-01-01)

## Features

- Update embedded device configuration to v5.101:
  - Add Velvet Rituals device definitions (`velvet.yml`; #984, `48e4c1fb`).
  - Add Amorelie Joy battery level input feature (`amorelie-joy.yml`; #1052, `343aed43`).
  - Add optional per-device write pacing interval (`message_gap_ms`) to the v5 device config schema and configure a 20 ms start interval for Kiiroo Keon 2 (#1049, `41f4855e`).

## Bugfixes

- Fix Kiiroo v3 (Keon 2) battery reporting configuration (`kiiroo-v3.yml`; #1049, `023d341a`).
- Inherit base `message_gap_ms` timing from base device definitions without persisting it as a user override (`4f1317cb`).

# 13.0.1 (2026-12-29)

## Bugfixes

- Omit `None` `identifier` fields during serialization (along with `BluetoothLEManufacturerData::data` and `UserConfigFile::user_configs`) and allow `null` for `user_configs.devices[].identifier.identifier` in the v5 schema so configs with timed-out device lookups do not fail validation on startup (#1045, `e35c6f81`).
- Update embedded device configuration to v5.96: move Lelo F1S V3 back to `lelo-f1sv2` to restore dual-revision support for both SDK and Harmony hardware (#1036, `5bede507`).

# 13.0.0 (2026-12-29)

## Breaking Changes

- Update `buttplug_core` dependency to 12.0.0.

## Features

- Update embedded device configuration to v5.95:
  - Add device definitions for Galaku GK-Cyber (G192) (#863), Auxfun Mid Sex Machine (#869), We-Vibe Sync Go (#794), Hismith Max (#1006), Svakom Klitty (#1007), JoyHub Pylon (#959), Honey Play Box Cupid (#997), Lovense Nora 2 (#1019), Galaku Peach Air (#1010), TryFun Rock and META2SE/BH2PRO/BHSE/BHMAX (#980, `59c3c9b4`, `74e31287`), DG-Lab Civet and Opossum (#966, `3c98361b`, `c0db2de2`), VibesOnly (`68f8ce31`), Mizz Zee v4/v5 (`82dfee4f`, `d9fbd43e`), AAV Peristaltic Prostate Stimulator (`a9f567dc`), Arcwave Orbit (`2bfc8660`), Kaotik Labs (`d5010b3d`), We-Vibe Chorus Pro (`fdda49e1`), MagicMotion Flamingo Max (`5223ee5f`), Kiiroo Keon 2 "Wild Life Limited Edition" (`a4ea93bc`), Kiiroo Julio (`6a98e40b`), Secret Lover Bill (`ddc1e2e0`), Mononii Skullman (`eae5ae0e`), IntoYou Prostate Massager (`62e8403e`), Tingon M2 (`b5a38ec2`), additional Utimi (`035ee4c0`), and JoyHub devices (Pyrra, Mega, Paean, Ping, Vegar, Pelor, Eudora; `693554d6`, `224ddf34`, `fc868fd7`, `ac88e890`, `f5da0e5b`, `46e0363f`, `7214f0bf`).
  - Add Satisfyer BLE battery level sensor support (#787) and We-Vibe Wand 2 battery level (`71a03c26`).
  - Add Svakom Ella Neo / Pulse Lite Neo advertised names (#995), HPB-134 identifier for Vibrosa Mini (#992), new Galaku Unicorn identifier (`1cd42e13`), and wider Hismith name matcher (`98f5309b`).
  - Switch Svakom Alex V2 to oscillator (#1016).

## Bugfixes

- Remove duplicate device and feature ids from protocol configs (device config v5.82 and v5.83; #987, `a2345d4c`, `161b28bc`). Device ids are resolved globally when loading user configs, so a shared device id could attach a saved user config to the wrong device; a feature id repeated within a device resolved to the wrong feature. Saved user configs for these devices will lose their custom settings once and be rebuilt from the base definitions: DG-Lab Opossum, Duopeak Saphette, Honey Play Box Oly 2, Honey Play Box Puff, JoyHub Mecha, JoyHub Ping, The Handy (FW4+), Umove, Vibio.
- Svakom Jordan thrust (oscillate) now has a 0–255 speed range instead of 0–5, matching the hardware (device config v5.84; `e7b549af`). Saved user configs with a custom oscillate range were limited on the old 0–5 scale and will only reach near-zero thrust until the range is reset.
- Validate user outputs, inherit base defaults, and preserve user restrictions when stale outputs or empty feature lists are present (#788, #1026, `cd9c64ea`, `9338f054`).
- Filter disabled outputs when converting to `DeviceFeatureOutput` (#873, `a8f3c8d8`).
- Set Vorze Piston max linear position to 200 (#996, `c3f0e328`).
- Fix JoyHub Pyrra vibrator output and Utimi typo (`224113db`).

## Other

- Fail the device config build when protocol files contain duplicate device or feature ids (`3406e41a`). SDL gamepad layouts are exempt from the cross-device feature rule, since they share channel feature ids so user settings survive a layout change.
- Update external dependencies (`jsonschema` 0.68.0, `uuid` 1.30.0, `thiserror` 2.0.27, etc.).

# 12.0.1 (2026-09-27)

## Bugfixes

- Re-add the `xinput` protocol definition (device config v5.57) so gamepads keep working with clients that still expect it.

# 12.0.0 (2026-09-18)

## Breaking Changes

- Replace the Rust `XInputSpecifier` and `ProtocolCommunicationSpecifier::XInput` with SDL gamepad equivalents.
- Replace the serialized `xinput` protocol/config tag with `sdl-gamepad`; saved configs using the removed schema may be invalid and must be rebuilt or migrated.

## Features

- Add SDL gamepad definitions, capability-based layout selection, and battery input support. The new battery features change SDL gamepad feature counts; saved SDL gamepad configs may be invalidated and rebuilt from base definitions on their next save.
- Add device configurations for HoneyPlayBox KaiPro, more Sexverse devices, Luvmazer Passion    
  Tether Ring, iToys Lach, Adorime Panty Vibration, Various Galaku/Joyhub devices

# 11.0.0 (2026-07-28)

## Features

- Add device configurations for F-Machine Alpha, Kiiroo Keon 2, Kiiroo Spot 2, Lovense Fizz, OSSM, Umove, Vibio, Yiciyuan YCY-FJB-01 and YCY-FJB-02, and additional JoyHub, Lelo, and Svakom devices

## Other

- Update buttplug crates to 11.0.0

# 10.1.1 (2026-06-01)

## Features

- Device Support
  - Adorime Anal Vibrator 2
  - Bestvibe Rotational Vibration
  - Honey Play Box Frenzy
  - Honey Play Box Noah
  - JoyHub Aurora II
  - JoyHub Mystor
  - JoyHub Phantom
  - JoyHub Pixel
  - JoyHub Rose Star
  - JoyHub Sync Flare
  - JoyHub Thelma
  - JoyHub Vortus
  - JoyHub Vows
  - Lelo Boomerang
  - Luvmazer Fantasy Nova
  - Luvmazer Rose Finger Vibe
  - WeVibe Jive Lite

## Bugfixes

- Add new JoyHub Rosella 2 and Svakom Pulse Lite Neo identifiers
- Add heater support to JoyHub Thermos

# 10.1.0 (2026-05-31)

## Features

- Move device configuration to v5
- Add simulated device configuration and archetype support
- Device Support
  - JoyHub Valora (J-Volt)
  - JoyHub Rowdy
  - Utimi KnotVibe ThrustMaster
  - Additional Lelo, HoneyPlayBox, and Lovense devices

## Bugfixes

- Support shortened Vorze UFO TW BLE names on Windows
- Fix TCode maximums
- Fix disabled device feature handling and `simulated_devices` schema support

# 10.0.3 (2026-04-01)

## Features

- Device Support
  - Various Joyhub Devices
  - TryFun Rock
  - MyMuse Link Plus

## Bugfixes

- Vorze Omorfi naming fix

# 10.0.2 (2026-03-13)

- Device Support
  - HoneyPlayBox devices
  - Various JoyHub devices

# 10.0.1 (2026-02-07)

## Bugfixes

- Make user-set message_gap_ms an Option, fix position in user config schema

# 10.0.0 (2026-01-31)

## Features

- Add devices
  - KGoal Boost
  - Adorime Cockring
  - Luvmazer Dildo
  - Add Temp/LED to Joyhub devices
  - Lovense Lush Anal
  - Svakom protocol fixes
  - Joyhub Dodge
- Fixup configurations for v4 spec final configs

# 10.0.0-beta4 (2025-12-29)

## Features

- Update name of Input property fields for DeviceList
  - This will be a breaking change between beta3 and beta4

# 10.0.0-beta3 (2025-12-26)

## Features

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
- Update Dependencies

## Bugfixes

- New Svakom Mimiki identifier

# 10.0.0-beta2 (2025-10-18)

## Features

- Change heater type to temperature

# 10.0.0-beta1 (2025-10-12)

## Features

- Split hardware manager library into own crate
- That's it really, hardware managers didn't change much this revision

# Earlier Versions

- See [Buttplug Crate CHANGELOG.md](../buttplug/CHANGELOG.md)
