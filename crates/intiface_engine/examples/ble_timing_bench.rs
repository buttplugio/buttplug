//! Run one trace per invocation. Live runs require a secured, unloaded KEON2.
//! Film the terminal marker and device together. Position stop is not a physical halt.

#[path = "ble_timing_bench/capture.rs"]
mod capture;

use anyhow::{Context, Result, bail, ensure};
use buttplug_core::message::*;
use buttplug_server::{
  ButtplugServer, ButtplugServerBuilder, device::ServerDeviceManagerBuilder,
  message::ButtplugClientMessageVariant,
};
use buttplug_server_device_config::{
  BaseDeviceIdentifier, BluetoothLESpecifier, DeviceConfigurationManagerBuilder,
  ProtocolCommunicationSpecifier::BluetoothLE, ServerDeviceDefinitionBuilder,
  load_protocol_configs,
};
use buttplug_server_hwmgr_btleplug::BtlePlugCommunicationManagerBuilder;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::time::{sleep, sleep_until, timeout};

const PROTOCOL: &str = "kiiroo-v3";
const MARKER: u32 = 85;

#[derive(Debug, PartialEq, Clone, Copy)]
struct Sample {
  offset_ms: u64,
  position: u32,
  duration_ms: u32,
}

fn trajectory(mode: &str) -> Result<Vec<Sample>> {
  let mut samples = Vec::new();
  let end = match mode {
    "keyframes" => {
      for (offset_ms, position, duration_ms) in [
        (0, 40, 400),
        (500, 60, 70),
        (570, 40, 70),
        (640, 60, 70),
        (710, 40, 70),
      ] {
        samples.push(Sample {
          offset_ms,
          position,
          duration_ms,
        });
      }
      1000
    }
    "2s" | "30s" => {
      let end = if mode == "2s" { 2000 } else { 30000 };
      for offset_ms in (0..end).step_by(5) {
        // One position unit per tick keeps ingress deduplication from thinning the trace.
        let phase = ((offset_ms / 5 + 25) % 100) as u32;
        samples.push(Sample {
          offset_ms,
          position: 75 - phase.abs_diff(50),
          duration_ms: 50,
        });
      }
      end
    }
    _ => bail!("expected keyframes, 2s or 30s"),
  };
  samples.push(Sample {
    offset_ms: end,
    position: MARKER,
    duration_ms: 300,
  });
  Ok(samples)
}

fn selected(events: &[Value], gap_ms: u32) -> Result<u32> {
  let mut connected = events.iter().filter(|e| e["event"] == "connected");
  let device = connected.next().context("no device resolved")?;
  ensure!(connected.next().is_none(), "ambiguous device selection");
  ensure!(
    device["name"] == "KEON2"
      && device["protocol"] == PROTOCOL
      && device["gap_ms"] == gap_ms
      && device["paced"] == true,
    "unexpected device or timing: {device}"
  );
  Ok(
    device["device_index"]
      .as_u64()
      .context("missing device index")?
      .try_into()?,
  )
}

async fn send(server: &ButtplugServer, msg: impl Into<ButtplugClientMessageV4>) -> Result<()> {
  timeout(
    Duration::from_secs(3),
    server.parse_message(ButtplugClientMessageVariant::V4(msg.into())),
  )
  .await?
  .map_err(|e| anyhow::anyhow!("server rejected command: {e:?}"))?;
  Ok(())
}

fn bench_config(gap_ms: u32) -> Result<buttplug_server_device_config::DeviceConfigurationManager> {
  let base = load_protocol_configs(&None, &None, false)?.finish()?;
  let mut config = DeviceConfigurationManagerBuilder::default();
  let id = BaseDeviceIdentifier::new_with_identifier(PROTOCOL, "KEON2");
  let definition = base
    .base_device_definitions()
    .get(&id)
    .context("missing KEON2 definition")?;
  let keon = ServerDeviceDefinitionBuilder::from_user(definition)
    .message_gap_ms(Some(gap_ms))
    .finish();
  config.base_device_definition(&id, keon.into());
  let services = base
    .base_communication_specifiers()
    .get(PROTOCOL)
    .context("missing protocol")?
    .iter()
    .find_map(|spec| match spec {
      BluetoothLE(ble) if ble.names().contains("KEON2") => Some(ble.services().clone()),
      _ => None,
    })
    .context("missing KEON2 services")?;
  let ble = BluetoothLESpecifier::new(
    ["KEON2".into()].into(),
    vec![],
    Default::default(),
    services,
  );
  config.communication_specifier(PROTOCOL, &[BluetoothLE(ble)]);
  Ok(config.finish()?)
}

fn server(gap_ms: u32) -> Result<ButtplugServer> {
  let manager = ServerDeviceManagerBuilder::new(bench_config(gap_ms)?)
    .comm_manager(BtlePlugCommunicationManagerBuilder::default())
    .finish()?;
  Ok(ButtplugServerBuilder::new(manager).finish()?)
}

fn check_tx(events: &[Value], marker_ms: f64) -> Result<()> {
  let mut marker = false;
  for event in events.iter().filter(|e| e["event"] == "tx") {
    ensure!(event["ok"] == true, "failed TX: {event}");
    let data = &event["data"];
    if data[0] == 3
      && data[1] == 0
      && data[3] == MARKER
      && event["tx_started_at_ms"]
        .as_f64()
        .is_some_and(|t| t >= marker_ms)
    {
      marker = true;
    }
  }
  ensure!(marker, "missing marker TX");
  Ok(())
}

fn parse_args<'a>(args: &[&'a str]) -> Result<(&'a str, Option<u32>)> {
  match args {
    [] => Ok(("keyframes", None)),
    ["--offline", mode] => Ok((mode, None)),
    ["--live", "KEON2", "battery"] => Ok(("battery", Some(75))),
    [
      "--live",
      "KEON2",
      mode @ ("keyframes" | "2s" | "30s"),
      "--gap-ms",
      gap,
    ] => {
      let gap = gap.parse()?;
      ensure!(
        matches!(gap, 75 | 50 | 30 | 25 | 20),
        "unsupported gap: {gap}"
      );
      Ok((mode, Some(gap)))
    }
    _ => bail!(
      "usage: ble_timing_bench --offline <keyframes|2s|30s> or --live KEON2 battery or --live KEON2 <keyframes|2s|30s> --gap-ms <75|50|30|25|20>"
    ),
  }
}

#[tokio::main]
async fn main() -> Result<()> {
  let args: Vec<_> = std::env::args().skip(1).collect();
  let (mode, live_gap) = parse_args(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
  let battery_only = live_gap.is_some() && mode == "battery";
  let samples = if battery_only {
    vec![]
  } else {
    trajectory(mode)?
  };
  let Some(gap_ms) = live_gap else {
    for s in samples {
      println!(
        "{}",
        json!({"event":"planned", "offset_ms":s.offset_ms, "position":s.position, "duration_ms":s.duration_ms})
      );
    }
    return Ok(());
  };

  let origin = Instant::now();
  let snapshot = capture::install(origin);
  let server = server(gap_ms)?;
  send(
    &server,
    RequestServerInfoV4::new(
      "BLE timing bench",
      BUTTPLUG_CURRENT_API_MAJOR_VERSION,
      BUTTPLUG_CURRENT_API_MINOR_VERSION,
    ),
  )
  .await?;
  send(&server, StartScanningV0::default()).await?;
  sleep(Duration::from_secs(10)).await;
  send(&server, StopScanningV0::default()).await?;
  sleep(Duration::from_secs(1)).await;
  let index = selected(&snapshot(), gap_ms)?;
  ensure!(
    server.device_manager().device_info(index).is_some(),
    "device disconnected"
  );

  if battery_only {
    let read = InputCmdV4::new(index, 1, InputType::Battery, InputCommandType::Read);
    let response = timeout(
      Duration::from_secs(5),
      server.parse_message(ButtplugClientMessageVariant::V4(read.into())),
    )
    .await?
    .map_err(|e| anyhow::anyhow!("battery read failed: {e:?}"))?;
    println!("{response:?}");
    return Ok(());
  }

  let mut ingress = Vec::with_capacity(samples.len());
  let start = Instant::now();
  let mut result = Ok(());
  for (i, sample) in samples.iter().enumerate() {
    let deadline = start + Duration::from_millis(sample.offset_ms);
    sleep_until(deadline.into()).await;
    if samples
      .get(i + 1)
      .is_some_and(|next| start.elapsed() >= Duration::from_millis(next.offset_ms))
    {
      continue;
    }
    let command = OutputCommand::HwPositionWithDuration(OutputHwPositionWithDuration::new(
      sample.position,
      sample.duration_ms,
    ));
    let actual = origin.elapsed().as_secs_f64() * 1000.0;
    result = send(&server, OutputCmdV4::new(index, 0, command)).await;
    ingress.push((sample, actual, result.is_ok()));
    if result.is_err() {
      break;
    }
  }
  if result.is_ok() {
    eprintln!("MARKER / observing for 5 seconds");
  }
  sleep(Duration::from_secs(5)).await;
  let events = snapshot();
  let start_ms = start.duration_since(origin).as_secs_f64() * 1000.0;
  let dropped = samples.len() - ingress.len();
  println!(
    "{}",
    json!({"event":"run", "mode":mode, "requested_gap_ms":gap_ms, "os":std::env::consts::OS, "build":env!("VERGEN_GIT_SHA"), "built_at":env!("VERGEN_BUILD_TIMESTAMP"), "dropped":dropped})
  );
  for (s, actual, admitted) in &ingress {
    println!(
      "{}",
      json!({"event":"ingress", "intended_at_ms":start_ms + s.offset_ms as f64, "actual_at_ms":actual, "position":s.position, "duration_ms":s.duration_ms, "admitted":admitted})
    );
  }
  for event in &events {
    println!("{event}");
  }
  result?;
  ensure!(selected(&events, gap_ms)? == index, "device changed");
  check_tx(&events, ingress.last().context("no ingress")?.1)?;
  ensure!(dropped == 0, "dropped {dropped} samples");
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn bundled_config_targets_keon_only() {
    let config = bench_config(75).unwrap();
    let specs = config.base_communication_specifiers();
    assert_eq!(specs.len(), 1);
    let BluetoothLE(ble) = &specs[PROTOCOL][0] else {
      panic!("expected a BLE specifier");
    };
    assert_eq!(ble.names().len(), 1);
    assert!(ble.names().contains("KEON2"));
  }

  #[test]
  fn motion_requires_an_explicit_supported_gap() {
    assert_eq!(parse_args(&[]).unwrap(), ("keyframes", None));
    assert_eq!(parse_args(&["--offline", "2s"]).unwrap(), ("2s", None));
    assert_eq!(
      parse_args(&["--live", "KEON2", "battery"]).unwrap(),
      ("battery", Some(75))
    );
    assert!(parse_args(&["--live", "KEON2", "2s"]).is_err());
    assert!(parse_args(&["--live", "KEON2", "2s", "--gap-ms", "15"]).is_err());
    assert!(parse_args(&["--live", "other", "2s", "--gap-ms", "20"]).is_err());
    let id = BaseDeviceIdentifier::new_with_identifier(PROTOCOL, "KEON2");
    for gap in [75, 50, 30, 25, 20] {
      let (_, requested) =
        parse_args(&["--live", "KEON2", "2s", "--gap-ms", &gap.to_string()]).unwrap();
      assert_eq!(requested, Some(gap));
      let config = bench_config(gap).unwrap();
      assert_eq!(
        config.base_device_definitions()[&id].message_gap_ms(),
        requested
      );
    }
  }

  #[test]
  fn matching_phase_and_marker() {
    let short = trajectory("2s").unwrap();
    let long = trajectory("30s").unwrap();
    assert_eq!((short.len(), long.len()), (401, 6001));
    for (i, s) in long[..6000].iter().enumerate() {
      assert_eq!(s.offset_ms, i as u64 * 5);
      assert_eq!(s.position, short[i % 400].position);
      if i > 0 {
        assert_eq!(s.position.abs_diff(long[i - 1].position), 1);
      }
    }
    let keys = trajectory("keyframes").unwrap();
    assert_eq!(keys[2].offset_ms - keys[1].offset_ms, 70);
    assert!(keys[1].position > keys[2].position && keys[2].position < keys[3].position);
    for trace in [keys, short, long] {
      assert_eq!(trace.last().unwrap().position, MARKER);
      assert!(
        trace[..trace.len() - 1]
          .iter()
          .all(|s| s.position != MARKER)
      );
    }
  }

  #[test]
  fn rejects_ambiguous_or_wrong_device() {
    let device = json!({"event":"connected", "name":"KEON2", "protocol":PROTOCOL, "gap_ms":20, "paced":true, "device_index":2});
    assert_eq!(selected(std::slice::from_ref(&device), 20).unwrap(), 2);
    assert!(selected(&[device.clone(), device.clone()], 20).is_err());
    assert!(selected(std::slice::from_ref(&device), 75).is_err());
    let mut unpaced = device.clone();
    unpaced["paced"] = json!(false);
    assert!(selected(&[unpaced], 20).is_err());
    for field in ["name", "protocol", "gap_ms", "paced"] {
      let mut wrong = device.clone();
      wrong[field] = Value::Null;
      assert!(selected(&[wrong], 20).is_err());
    }
  }

  #[test]
  fn requires_marker_submission() {
    let tx = json!({"event":"tx", "data":[3,0,50,MARKER], "ok":true, "tx_started_at_ms":10});
    assert!(check_tx(&[], 0.0).is_err());
    assert!(check_tx(&[tx.clone()], 11.0).is_err());
    check_tx(&[tx], 9.0).unwrap();
  }
}
