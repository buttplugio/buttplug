// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::device::hardware::{HardwareEvent, HardwareSubscribeCmd};
use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareWriteCmd},
  protocol::{ProtocolHandler, ProtocolIdentifier, ProtocolInitializer, ProtocolKeepaliveStrategy},
};
use async_trait::async_trait;
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server_device_config::Endpoint;
use buttplug_server_device_config::{
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use prost::Message;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use uuid::{Uuid, uuid};

#[allow(clippy::enum_variant_names)]
mod handy_rpc {
  include!("./hdy_rpc.rs");
}

const THEHANDY_V3_PROTOCOL_UUID: Uuid = uuid!("f148e5a6-91fe-4666-944f-2fcec62846af");
const THEHANDY_V3_SUBSCRIBE_UUID: Uuid = uuid!("55392f4a-7dcb-435f-a33d-38ec4c1d7d7e");

/// Environment switch for HdspXpTSet.stop_on_target.
///
/// Upstream sends `false` (#893: asymmetric motion on Handy 2). With `false` the device keeps moving at
/// the commanded velocity after reaching the target until the next command arrives, so holds and short
/// mid-range strokes run into the end stops. This build defaults to `true`; set
/// `BUTTPLUG_HANDY_STOP_ON_TARGET=0` (or `false`/`no`/`off`) to get the upstream behaviour back.
const STOP_ON_TARGET_ENV: &str = "BUTTPLUG_HANDY_STOP_ON_TARGET";

/// Environment switch for the write type of position commands.
///
/// Upstream writes HdspXpTSet with response. The ATT round trip blocks the characteristic for one
/// connection event pair (~60 ms measured on hw0): at 10 commands/s that is more than half of the time,
/// and any other GATT client writing in that window gets `org.bluez.Error.InProgress` (or makes our
/// write fail and the position is silently dropped). The device answers the RPC on the notify endpoint
/// either way, so this build writes position commands without response.
/// `BUTTPLUG_HANDY_WRITE_WITH_RESPONSE=1` restores the upstream behaviour.
const WRITE_WITH_RESPONSE_ENV: &str = "BUTTPLUG_HANDY_WRITE_WITH_RESPONSE";

/// Environment switch for StopCmd on the linear feature.
///
/// Upstream has no stop for position outputs: StopCmd (pause, client disconnect, ping timeout) lets a
/// running move finish, on a slow move that is seconds of travel after the picture stopped. This build
/// answers StopCmd with RequestHdspStop, which halts the slider where it is (measured on hw0: no
/// overshoot, no jump back). `BUTTPLUG_HANDY_STOP_CMD=0` restores the upstream behaviour.
const STOP_CMD_ENV: &str = "BUTTPLUG_HANDY_STOP_CMD";

fn flag_from(value: Option<&str>, default: bool) -> bool {
  match value.map(|v| v.trim().to_ascii_lowercase()) {
    Some(v) if matches!(v.as_str(), "0" | "false" | "no" | "off") => false,
    Some(v) if matches!(v.as_str(), "1" | "true" | "yes" | "on") => true,
    Some(v) if !v.is_empty() => {
      warn!(
        "TheHandy v3: unknown switch value {:?}, using default {}",
        v, default
      );
      default
    }
    _ => default,
  }
}

fn stop_on_target_from(value: Option<&str>) -> bool {
  flag_from(value, true)
}

fn write_with_response_from(value: Option<&str>) -> bool {
  flag_from(value, false)
}

fn stop_cmd_from(value: Option<&str>) -> bool {
  flag_from(value, true)
}

fn stop_cmd() -> bool {
  static VALUE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
  *VALUE.get_or_init(|| {
    let v = stop_cmd_from(std::env::var(STOP_CMD_ENV).ok().as_deref());
    info!(
      "TheHandy v3: StopCmd halts the slider = {} ({})",
      v, STOP_CMD_ENV
    );
    v
  })
}

fn position_write_with_response() -> bool {
  static VALUE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
  *VALUE.get_or_init(|| {
    let v = write_with_response_from(std::env::var(WRITE_WITH_RESPONSE_ENV).ok().as_deref());
    info!(
      "TheHandy v3: position write_with_response = {} ({})",
      v, WRITE_WITH_RESPONSE_ENV
    );
    v
  })
}

fn stop_on_target() -> bool {
  static VALUE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
  *VALUE.get_or_init(|| {
    let v = stop_on_target_from(std::env::var(STOP_ON_TARGET_ENV).ok().as_deref());
    info!(
      "TheHandy v3: stop_on_target = {} ({})",
      v, STOP_ON_TARGET_ENV
    );
    v
  })
}

mod hsp;

pub mod setup {
  use crate::device::protocol::{ProtocolIdentifier, ProtocolIdentifierFactory};

  #[derive(Default)]
  pub struct TheHandyV3IdentifierFactory {}

  impl ProtocolIdentifierFactory for TheHandyV3IdentifierFactory {
    fn identifier(&self) -> &str {
      "thehandy-v3"
    }

    fn create(&self) -> Box<dyn ProtocolIdentifier> {
      Box::new(super::TheHandyV3Identifier::default())
    }
  }
}

#[derive(Default)]
pub struct TheHandyV3Identifier {}

#[async_trait]
impl ProtocolIdentifier for TheHandyV3Identifier {
  async fn identify(
    &mut self,
    hardware: Arc<Hardware>,
    _: ProtocolCommunicationSpecifier,
  ) -> Result<(UserDeviceIdentifier, Box<dyn ProtocolInitializer>), ButtplugDeviceError> {
    let bits: Vec<&str> = hardware.name().split('_').collect();
    let name = if bits.len() > 2 { bits[1] } else { "unknown" };
    Ok((
      UserDeviceIdentifier::new(hardware.address(), "thehandy-v3", &Some(name.to_owned())),
      Box::new(TheHandyV3Initializer::default()),
    ))
  }
}

#[derive(Default)]
pub struct TheHandyV3Initializer {}

#[async_trait]
impl ProtocolInitializer for TheHandyV3Initializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let mut event_receiver = hardware.event_stream();
    hardware
      .subscribe(&HardwareSubscribeCmd::new(
        THEHANDY_V3_SUBSCRIBE_UUID,
        Endpoint::Rx,
      ))
      .await?;

    let ping_payload = handy_rpc::RpcMessage {
      r#type: handy_rpc::MessageType::Request as i32,
      message: Some(handy_rpc::rpc_message::Message::Request(
        handy_rpc::Request {
          id: 1,
          params: Some(handy_rpc::request::Params::RequestBatteryGet(
            handy_rpc::RequestBatteryGet {},
          )),
        },
      )),
    };
    let mut ping_buf = vec![];
    ping_payload
      .encode(&mut ping_buf)
      .expect("Infallible encode.");

    debug!("Send {:02X?}", ping_buf);
    let msg = HardwareWriteCmd::new(&[THEHANDY_V3_PROTOCOL_UUID], Endpoint::Tx, ping_buf, false);
    hardware.write_value(&msg).await?;

    let event = event_receiver.recv().await;
    if let Ok(HardwareEvent::Notification(_, _, n)) = event {
      debug!(
        "Got {:02X?} {:?}",
        n,
        handy_rpc::RpcMessage::decode(n.as_slice()) // We get battery info!
      );
    }

    let ping_payload = handy_rpc::RpcMessage {
      r#type: handy_rpc::MessageType::Request as i32,
      message: Some(handy_rpc::rpc_message::Message::Request(
        handy_rpc::Request {
          id: 2,
          params: Some(handy_rpc::request::Params::RequestCapabilitiesGet(
            handy_rpc::RequestCapabilitiesGet {},
          )),
        },
      )),
    };
    let mut ping_buf = vec![];
    ping_payload
      .encode(&mut ping_buf)
      .expect("Infallible encode.");

    debug!("Send {:02X?}", ping_buf);
    let msg = HardwareWriteCmd::new(&[THEHANDY_V3_PROTOCOL_UUID], Endpoint::Tx, ping_buf, false);
    hardware.write_value(&msg).await?;

    let event = event_receiver.recv().await;
    if let Ok(HardwareEvent::Notification(_, _, n)) = event {
      debug!(
        "Got {:02X?} {:?}",
        n,
        handy_rpc::RpcMessage::decode(n.as_slice())
      );
      // I'm only getting errors back for this... Which suggests the protobuf is out-of-sync for my firmware?
    }

    Ok(Arc::new(TheHandyV3::new(hardware)))
  }
}

#[derive(Default)]
pub struct TheHandyV3 {
  seq: Arc<AtomicU32>,
  /// HSP stream link, `None` = upstream style HdspXpTSet per command (switch off, or unit tests).
  hsp: Option<hsp::HspLink>,
}

impl TheHandyV3 {
  fn new(hardware: Arc<Hardware>) -> Self {
    let seq = Arc::new(AtomicU32::new(0));
    let hsp = if hsp::enabled() {
      Some(hsp::HspLink::spawn(hardware, seq.clone(), hsp::buffer_ms()))
    } else {
      None
    };
    Self { seq, hsp }
  }

  /// RequestHdspStop: halt the slider where it is. Written with response, a stop must not get lost and
  /// the StopCmd path waits for the write to reach the hardware.
  fn position_stop_commands(&self, feature_id: Uuid) -> Vec<HardwareCommand> {
    let payload = handy_rpc::RpcMessage {
      r#type: handy_rpc::MessageType::Request as i32,
      message: Some(handy_rpc::rpc_message::Message::Request(
        handy_rpc::Request {
          id: self.seq.fetch_add(1, Ordering::Relaxed),
          params: Some(handy_rpc::request::Params::RequestHdspStop(
            handy_rpc::RequestHdspStop {},
          )),
        },
      )),
    };
    let mut buf = vec![];
    payload.encode(&mut buf).expect("Infallible encode.");
    vec![HardwareWriteCmd::new(&[feature_id], Endpoint::Tx, buf, true).into()]
  }
}

impl ProtocolHandler for TheHandyV3 {
  fn keepalive_strategy(&self) -> ProtocolKeepaliveStrategy {
    let ping_payload = handy_rpc::Request {
      id: self.seq.fetch_add(1, Ordering::Relaxed),
      params: Some(handy_rpc::request::Params::RequestCapabilitiesGet(
        handy_rpc::RequestCapabilitiesGet {},
      )),
    };
    let mut ping_buf = vec![];
    ping_payload
      .encode(&mut ping_buf)
      .expect("Infallible encode.");

    ProtocolKeepaliveStrategy::HardwareRequiredRepeatPacketStrategy(HardwareWriteCmd::new(
      &[THEHANDY_V3_PROTOCOL_UUID],
      Endpoint::Tx,
      ping_buf,
      true,
    ))
  }

  fn deduplicate_output_commands(&self) -> bool {
    // HSP: a repeated (position, duration) is the next point of the stream, not a no-op.
    self.hsp.is_none()
  }

  fn handle_hw_position_with_duration_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    position: u32,
    duration: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    if let Some(link) = &self.hsp {
      link.linear(position, duration);
      return Ok(vec![]);
    }
    let linear_payload = handy_rpc::RpcMessage {
      r#type: handy_rpc::MessageType::Request as i32,
      message: Some(handy_rpc::rpc_message::Message::Request(
        handy_rpc::Request {
          id: self.seq.fetch_add(1, Ordering::Relaxed),
          params: Some(handy_rpc::request::Params::RequestHdspXpTSet(
            handy_rpc::RequestHdspXpTSet {
              stop_on_target: stop_on_target(),
              t: duration,                  // time in ms
              xp: position as f32 / 100f32, // position 0.0-1.0
            },
          )),
        },
      )),
    };
    let mut linear_buf = vec![];
    linear_payload
      .encode(&mut linear_buf)
      .expect("Infallible encode.");
    Ok(vec![
      HardwareWriteCmd::new(
        &[feature_id],
        Endpoint::Tx,
        linear_buf,
        position_write_with_response(),
      )
      .into(),
    ])
  }

  fn handle_position_stop_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
  ) -> Option<Result<Vec<HardwareCommand>, ButtplugDeviceError>> {
    if !stop_cmd() {
      return None;
    }
    if let Some(link) = &self.hsp {
      link.stop();
      return Some(Ok(vec![]));
    }
    Some(Ok(self.position_stop_commands(feature_id)))
  }

  fn handle_output_vibrate_cmd(
    &self,
    _feature_index: u32,
    feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    if let Some(link) = &self.hsp {
      // HVP switches the device mode, the next position command has to set the stream up again.
      link.forget();
    }
    let payload = handy_rpc::RpcMessage {
      r#type: handy_rpc::MessageType::Request as i32,
      message: Some(handy_rpc::rpc_message::Message::Request(
        handy_rpc::Request {
          id: self.seq.fetch_add(1, Ordering::Relaxed),
          params: Some(if speed == 0 {
            handy_rpc::request::Params::RequestHvpStop(handy_rpc::RequestHvpStop {})
          } else {
            handy_rpc::request::Params::RequestHvpSet(handy_rpc::RequestHvpSet {
              position: 0.0,                    // does nothing?
              amplitude: speed as f32 / 100f32, // vibe speed 0.0-1.0
              frequency: 100,                   // Not sure how to map this. 0-10000Hz
            })
          }),
        },
      )),
    };
    let mut buf = vec![];
    payload.encode(&mut buf).expect("Infallible encode.");
    Ok(vec![
      HardwareWriteCmd::new(&[feature_id], Endpoint::Tx, buf, true).into(),
    ])
  }
}

#[cfg(test)]
mod tests {
  use super::{TheHandyV3, handy_rpc};
  use crate::device::hardware::HardwareCommand;
  use crate::device::protocol::ProtocolHandler;
  use buttplug_server_device_config::Endpoint;
  use prost::Message;
  use uuid::uuid;

  #[test]
  fn stop_on_target_env_parsing() {
    use super::stop_on_target_from;
    assert!(stop_on_target_from(None));
    assert!(stop_on_target_from(Some("")));
    assert!(stop_on_target_from(Some("1")));
    assert!(stop_on_target_from(Some("true")));
    assert!(stop_on_target_from(Some("garbage")));
    for off in ["0", "false", "FALSE", " no ", "off", "Off"] {
      assert!(!stop_on_target_from(Some(off)), "{off}");
    }
  }

  #[test]
  fn write_with_response_env_parsing() {
    use super::write_with_response_from;
    assert!(!write_with_response_from(None));
    assert!(!write_with_response_from(Some("")));
    assert!(!write_with_response_from(Some("garbage")));
    assert!(!write_with_response_from(Some("0")));
    for on in ["1", "true", " YES ", "on"] {
      assert!(write_with_response_from(Some(on)), "{on}");
    }
  }

  #[test]
  fn position_command_sets_stop_on_target() {
    let position = 25;
    let duration = 1_500;
    let commands = TheHandyV3::default()
      .handle_hw_position_with_duration_cmd(
        0,
        uuid!("00000000-0000-0000-0000-000000000001"),
        position,
        duration,
      )
      .expect("position command should be created");

    let HardwareCommand::Write(write) = &commands[0] else {
      panic!("expected a hardware write command");
    };
    assert_eq!(write.endpoint(), Endpoint::Tx);
    // Not a literal: the switch is read from the environment once per process.
    assert_eq!(
      write.write_with_response(),
      super::position_write_with_response()
    );

    let message = handy_rpc::RpcMessage::decode(write.data().as_slice())
      .expect("position command should decode as an RPC message");
    assert_eq!(message.r#type, handy_rpc::MessageType::Request as i32);
    let Some(handy_rpc::rpc_message::Message::Request(request)) = message.message else {
      panic!("expected an RPC request");
    };
    assert_eq!(request.id, 0);
    let Some(handy_rpc::request::Params::RequestHdspXpTSet(params)) = request.params else {
      panic!("expected a position request");
    };
    assert_eq!(params.xp, 0.25);
    assert_eq!(params.t, duration);
    assert_eq!(params.stop_on_target, super::stop_on_target());
  }

  #[test]
  fn position_command_stays_small_for_any_request_id() {
    // Written without response, so the command must fit one ATT packet. Worst case: 5 byte varint id,
    // full travel, long duration. 32 bytes fit every MTU >= 35 (BlueZ negotiates 512 with the Handy).
    let handler = TheHandyV3 {
      seq: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(u32::MAX)),
      ..Default::default()
    };
    for (position, duration) in [(0, 0), (100, u32::MAX), (37, 123_456)] {
      let commands = handler
        .handle_hw_position_with_duration_cmd(
          0,
          uuid!("00000000-0000-0000-0000-000000000001"),
          position,
          duration,
        )
        .expect("position command should be created");
      let HardwareCommand::Write(write) = &commands[0] else {
        panic!("expected a hardware write command");
      };
      assert!(write.data().len() <= 32, "{} bytes", write.data().len());
    }
  }

  #[test]
  fn request_ids_wrap_instead_of_panicking() {
    let handler = TheHandyV3 {
      seq: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(u32::MAX)),
      ..Default::default()
    };
    let ids: Vec<u32> = (0..2)
      .map(|_| {
        let commands = handler
          .handle_hw_position_with_duration_cmd(
            0,
            uuid!("00000000-0000-0000-0000-000000000001"),
            50,
            100,
          )
          .expect("position command should be created");
        let HardwareCommand::Write(write) = &commands[0] else {
          panic!("expected a hardware write command");
        };
        let message = handy_rpc::RpcMessage::decode(write.data().as_slice()).expect("decodes");
        let Some(handy_rpc::rpc_message::Message::Request(request)) = message.message else {
          panic!("expected an RPC request");
        };
        request.id
      })
      .collect();
    assert_eq!(ids, vec![u32::MAX, 0]);
  }

  #[test]
  fn stop_cmd_env_parsing() {
    use super::stop_cmd_from;
    assert!(stop_cmd_from(None));
    assert!(stop_cmd_from(Some("")));
    assert!(stop_cmd_from(Some("1")));
    assert!(stop_cmd_from(Some("garbage")));
    for off in ["0", "false", " NO ", "off"] {
      assert!(!stop_cmd_from(Some(off)), "{off}");
    }
  }

  #[test]
  fn position_stop_is_hdsp_stop_written_with_response() {
    let handler = TheHandyV3 {
      seq: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(7)),
      ..Default::default()
    };
    let feature = uuid!("00000000-0000-0000-0000-000000000001");
    let commands = handler.position_stop_commands(feature);
    assert_eq!(commands.len(), 1);
    let HardwareCommand::Write(write) = &commands[0] else {
      panic!("expected a hardware write command");
    };
    assert_eq!(write.endpoint(), Endpoint::Tx);
    assert!(write.write_with_response());
    assert!(write.data().len() <= 32, "{} bytes", write.data().len());
    let message = handy_rpc::RpcMessage::decode(write.data().as_slice()).expect("decodes");
    assert_eq!(message.r#type, handy_rpc::MessageType::Request as i32);
    let Some(handy_rpc::rpc_message::Message::Request(request)) = message.message else {
      panic!("expected an RPC request");
    };
    assert_eq!(request.id, 7);
    assert!(matches!(
      request.params,
      Some(handy_rpc::request::Params::RequestHdspStop(_))
    ));
  }

  #[test]
  fn position_stop_shares_the_request_counter_with_moves() {
    let handler = TheHandyV3::default();
    let feature = uuid!("00000000-0000-0000-0000-000000000001");
    let id_of = |commands: &Vec<HardwareCommand>| {
      let HardwareCommand::Write(write) = &commands[0] else {
        panic!("expected a hardware write command");
      };
      let message = handy_rpc::RpcMessage::decode(write.data().as_slice()).expect("decodes");
      let Some(handy_rpc::rpc_message::Message::Request(request)) = message.message else {
        panic!("expected an RPC request");
      };
      request.id
    };
    let first = handler
      .handle_hw_position_with_duration_cmd(0, feature, 50, 100)
      .expect("position command should be created");
    let stop = handler.position_stop_commands(feature);
    let second = handler
      .handle_hw_position_with_duration_cmd(0, feature, 60, 100)
      .expect("position command should be created");
    assert_eq!((id_of(&first), id_of(&stop), id_of(&second)), (0, 1, 2));
  }

  #[test]
  fn stop_cmd_follows_the_switch() {
    // Read from the environment once per process, so compare instead of expecting a literal.
    let handler = TheHandyV3::default();
    let got = handler.handle_position_stop_cmd(0, uuid!("00000000-0000-0000-0000-000000000001"));
    assert_eq!(got.is_some(), super::stop_cmd());
  }

  #[test]
  fn protocols_without_a_stop_keep_the_upstream_behaviour() {
    struct Plain;
    impl ProtocolHandler for Plain {}
    assert!(
      Plain
        .handle_position_stop_cmd(0, uuid!("00000000-0000-0000-0000-000000000001"))
        .is_none()
    );
  }

  #[test]
  fn hdsp_path_keeps_the_deduplication() {
    assert!(TheHandyV3::default().deduplicate_output_commands());
  }

  #[test]
  fn vibrate_command_still_writes_with_response() {
    // Only position commands are streamed; everything else keeps the upstream acknowledged write.
    for speed in [0, 50] {
      let commands = TheHandyV3::default()
        .handle_output_vibrate_cmd(0, uuid!("00000000-0000-0000-0000-000000000001"), speed)
        .expect("vibrate command should be created");
      let HardwareCommand::Write(write) = &commands[0] else {
        panic!("expected a hardware write command");
      };
      assert!(write.write_with_response(), "speed {speed}");
    }
  }
}
