// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.
use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareEvent, HardwareSubscribeCmd, HardwareWriteCmd},
  protocol::{ProtocolHandler, ProtocolIdentifier, ProtocolInitializer},
};
use async_trait::async_trait;
use buttplug_core::{errors::ButtplugDeviceError, util::async_manager};
use buttplug_server_device_config::{
  Endpoint,
  ProtocolCommunicationSpecifier,
  ServerDeviceDefinition,
  UserDeviceIdentifier,
};
use futures::FutureExt;
use std::{
  sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
  },
  time::Duration,
};
use tokio::select;
use uuid::{Uuid, uuid};

const FREDORCH_COMMAND_TIMEOUT_MS: u64 = 100;
const FREDORCH_ROTORY_PROTOCOL_UUID: Uuid = uuid!("0ec6598a-bfd1-4f47-9738-e8cd8ace6473");

pub mod setup {
  use crate::device::protocol::{ProtocolIdentifier, ProtocolIdentifierFactory};
  #[derive(Default)]
  pub struct FredorchRotaryIdentifierFactory {}

  impl ProtocolIdentifierFactory for FredorchRotaryIdentifierFactory {
    fn identifier(&self) -> &str {
      "fredorch-rotary"
    }

    fn create(&self) -> Box<dyn ProtocolIdentifier> {
      Box::new(super::FredorchRotaryIdentifier::default())
    }
  }
}

#[derive(Default)]
pub struct FredorchRotaryIdentifier {}

#[async_trait]
impl ProtocolIdentifier for FredorchRotaryIdentifier {
  async fn identify(
    &mut self,
    hardware: Arc<Hardware>,
    _: ProtocolCommunicationSpecifier,
  ) -> Result<(UserDeviceIdentifier, Box<dyn ProtocolInitializer>), ButtplugDeviceError> {
    let identifier = if hardware.name().starts_with("DJ24S_") {
      "DJ24S".to_owned()
    } else {
      hardware.name().to_owned()
    };
    Ok((
      UserDeviceIdentifier::new(hardware.address(), "fredorch-rotary", &Some(identifier)),
      Box::new(FredorchRotaryInitializer::default()),
    ))
  }
}

#[derive(Default)]
pub struct FredorchRotaryInitializer {}

#[async_trait]
impl ProtocolInitializer for FredorchRotaryInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    _: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    warn!(
      "FredorchRotary device doesn't provide state feedback. If the device beeps twice, it is powered off and must be reconnected before it can be controlled!"
    );

    let mut event_receiver = hardware.event_stream();
    hardware
      .subscribe(&HardwareSubscribeCmd::new(
        FREDORCH_ROTORY_PROTOCOL_UUID,
        Endpoint::Rx,
      ))
      .await?;

    let init: Vec<(String, Vec<u8>)> = vec![
      (
        "Start the handshake".to_owned(),
        vec![0x55, 0x03, 0x99, 0x9c, 0xaa],
      ),
      (
        "Send the password".to_owned(),
        vec![
          0x55, 0x09, 0x21, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2a, 0xaa,
        ],
      ),
      (
        "Power up the device".to_owned(),
        vec![0x55, 0x03, 0x1f, 0x22, 0xaa],
      ),
      (
        "Stop the device".to_owned(),
        vec![0x55, 0x03, 0x24, 0x27, 0xaa],
      ),
    ];

    for data in init {
      debug!("FredorchRotary: {} - sent {:?}", data.0, data.1);
      hardware
        .write_value(&HardwareWriteCmd::new(
          &[FREDORCH_ROTORY_PROTOCOL_UUID],
          Endpoint::Tx,
          data.1.clone(),
          false,
        ))
        .await?;

      select! {
        event = event_receiver.recv().fuse() => {
          if let Ok(HardwareEvent::Notification(_, _, n)) = event {
            debug!("FredorchRotary: {} - received {:?}", data.0, n);
          } else {
            return Err(
              ButtplugDeviceError::ProtocolSpecificError(
                "FredorchRotary".to_owned(),
                "FredorchRotary Device disconnected while initialising.".to_owned(),
              )
            );
          }
        }
        _ = async_manager::sleep(Duration::from_millis(FREDORCH_COMMAND_TIMEOUT_MS)).fuse() => {
          // The after the password check, we won't get anything
        }
      }
    }

    Ok(Arc::new(FredorchRotary::new(hardware)))
  }
}

pub struct FredorchRotary {
  current_speed: Arc<AtomicU8>,
  target_speed: Arc<AtomicU8>,
}

async fn speed_update_handler(
  device: Arc<Hardware>,
  current_speed: Arc<AtomicU8>,
  target_speed: Arc<AtomicU8>,
) {
  info!("Entering FredorchRotary Control Loop");

  loop {
    let ts = target_speed.load(Ordering::Relaxed);
    let cs = current_speed.load(Ordering::Relaxed);

    trace!("FredorchRotary: {}c vs {}t", cs, ts);

    if ts != cs {
      let cmd: u8 = if ts == 0 {
        0x24
      } else if ts > cs {
        0x01
      } else {
        0x02
      };
      let update = device
        .write_value(&HardwareWriteCmd::new(
          &[FREDORCH_ROTORY_PROTOCOL_UUID],
          Endpoint::Tx,
          vec![0x55u8, 0x03, cmd, cmd + 3, 0xaa],
          false,
        ))
        .await;
      if update.is_ok() {
        debug!(
          "FredorchRotary: {}c vs {}t - speed {:?}",
          cs,
          ts,
          if ts == 0 {
            "STOP"
          } else if ts > cs {
            "+1"
          } else {
            "-1"
          }
        );
        current_speed.store(
          u8::max(
            if ts == 0 {
              0
            } else if ts > cs {
              cs + 1
            } else {
              cs - 1
            },
            0,
          ),
          Ordering::Relaxed,
        );
        continue;
      } else {
        info!("FredorchRotary update error: {:?}", update.err());
        break;
      }
    }

    async_manager::sleep(Duration::from_millis(FREDORCH_COMMAND_TIMEOUT_MS)).await;
  }
  info!("FredorchRotary control loop exiting, most likely due to device disconnection.");
}

impl FredorchRotary {
  fn new(device: Arc<Hardware>) -> Self {
    let current_speed = Arc::new(AtomicU8::new(0));
    let target_speed = Arc::new(AtomicU8::new(0));
    let current_speed_clone = current_speed.clone();
    let target_speed_clone = target_speed.clone();
    buttplug_core::spawn!("FredorchRotarySpeedUpdate", async move {
      speed_update_handler(device, current_speed_clone, target_speed_clone).await
    });
    Self {
      current_speed,
      target_speed,
    }
  }
}

impl ProtocolHandler for FredorchRotary {
  fn handle_output_oscillate_cmd(
    &self,
    _feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    let speed: u8 = speed as u8;
    self.target_speed.store(speed, Ordering::Relaxed);
    if speed == 0 {
      self.current_speed.store(speed, Ordering::Relaxed);
      Ok(vec![
        HardwareWriteCmd::new(
          &[FREDORCH_ROTORY_PROTOCOL_UUID],
          Endpoint::Tx,
          vec![0x55, 0x03, 0x24, 0x27, 0xaa],
          false,
        )
        .into(),
      ])
    } else {
      Ok(vec![])
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::hardware::{
    HardwareInternal,
    HardwareReadCmd,
    HardwareReading,
    HardwareUnsubscribeCmd,
  };
  use buttplug_core::message::OutputType;
  use buttplug_server_device_config::{BluetoothLESpecifier, load_protocol_configs};
  use futures::future::BoxFuture;
  use std::collections::HashMap;
  use tokio::sync::broadcast;

  struct StubHardware {
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl StubHardware {
    fn new() -> Self {
      let (event_sender, _) = broadcast::channel(1);
      Self { event_sender }
    }
  }

  impl HardwareInternal for StubHardware {
    fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      async { Ok(()) }.boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      self.event_sender.subscribe()
    }

    fn read_value(
      &self,
      msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
      let endpoint = msg.endpoint();
      async move { Ok(HardwareReading::new(endpoint, &[])) }.boxed()
    }

    fn write_value(
      &self,
      _msg: &HardwareWriteCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      async { Ok(()) }.boxed()
    }

    fn subscribe(
      &self,
      _msg: &HardwareSubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      async { Ok(()) }.boxed()
    }

    fn unsubscribe(
      &self,
      _msg: &HardwareUnsubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      async { Ok(()) }.boxed()
    }
  }

  #[tokio::test]
  async fn identify_normalizes_dj24s_and_resolves_auxfun_config() {
    let dcm = load_protocol_configs(&None, &None, false)
      .unwrap()
      .finish()
      .unwrap();
    let spec = ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      "DJ24S_4058",
      &HashMap::new(),
      &[],
    ));

    let dj24s_hw = Arc::new(Hardware::new(
      "DJ24S_4058",
      "F7:A9:67:F1:40:58",
      &[Endpoint::Tx, Endpoint::Rx],
      &None,
      false,
      Box::new(StubHardware::new()),
    ));
    let (dj24s_id, _) = FredorchRotaryIdentifier::default()
      .identify(dj24s_hw, spec.clone())
      .await
      .unwrap();
    assert_eq!(dj24s_id.identifier().as_deref(), Some("DJ24S"));

    let dj24s_def = dcm.device_definition(&dj24s_id).unwrap();
    assert_eq!(dj24s_def.name(), "Auxfun Mid Sex Machine");
    let dj24s_osc = dj24s_def
      .features()
      .get(&0)
      .unwrap()
      .get_output(OutputType::Oscillate)
      .unwrap();
    assert_eq!(
      dj24s_osc
        .as_value_properties()
        .unwrap()
        .value
        .step_limit()
        .end(),
      17
    );

    let m1_hw = Arc::new(Hardware::new(
      "M1_1234",
      "00:11:22:33:44:55",
      &[Endpoint::Tx, Endpoint::Rx],
      &None,
      false,
      Box::new(StubHardware::new()),
    ));
    let (m1_id, _) = FredorchRotaryIdentifier::default()
      .identify(m1_hw, spec)
      .await
      .unwrap();
    assert_eq!(m1_id.identifier().as_deref(), Some("M1_1234"));

    let m1_def = dcm.device_definition(&m1_id).unwrap();
    assert_eq!(m1_def.name(), "Fredorch Rotary Device");
    let m1_osc = m1_def
      .features()
      .get(&0)
      .unwrap()
      .get_output(OutputType::Oscillate)
      .unwrap();
    assert_eq!(
      m1_osc
        .as_value_properties()
        .unwrap()
        .value
        .step_limit()
        .end(),
      20
    );
  }
}
