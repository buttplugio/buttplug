// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use crate::device::{
  hardware::{Hardware, HardwareCommand, HardwareReadCmd, HardwareWriteCmd},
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
use std::{
  sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
  },
  time::Duration,
};
use uuid::{Uuid, uuid};

const SATISFYER_PROTOCOL_UUID: Uuid = uuid!("79a0ed0d-f392-4c48-967e-f4467438c344");
const SATISFYER_MANUFACTURER_COMPANY_ID: u16 = 93;

fn parse_satisfyer_model_id(data: &[u8]) -> Option<u32> {
  let bytes: [u8; 4] = data.try_into().ok()?;
  let id = u32::from_be_bytes(bytes);
  (id != 0).then_some(id)
}

pub mod setup {
  use crate::device::protocol::{ProtocolIdentifier, ProtocolIdentifierFactory};
  #[derive(Default)]
  pub struct SatisfyerIdentifierFactory {}

  impl ProtocolIdentifierFactory for SatisfyerIdentifierFactory {
    fn identifier(&self) -> &str {
      "satisfyer"
    }

    fn create(&self) -> Box<dyn ProtocolIdentifier> {
      Box::new(super::SatisfyerIdentifier::default())
    }
  }
}

#[derive(Default)]
pub struct SatisfyerIdentifier {}

#[async_trait]
impl ProtocolIdentifier for SatisfyerIdentifier {
  async fn identify(
    &mut self,
    hardware: Arc<Hardware>,
    specifier: ProtocolCommunicationSpecifier,
  ) -> Result<(UserDeviceIdentifier, Box<dyn ProtocolInitializer>), ButtplugDeviceError> {
    if let ProtocolCommunicationSpecifier::BluetoothLE(s) = &specifier {
      let mfr_id = s
        .manufacturer_data()
        .iter()
        .filter(|md| *md.company() == SATISFYER_MANUFACTURER_COMPANY_ID)
        .chain(
          s.manufacturer_data()
            .iter()
            .filter(|md| *md.company() != SATISFYER_MANUFACTURER_COMPANY_ID),
        )
        .find_map(|md| {
          md.data()
            .as_deref()
            .and_then(|data| parse_satisfyer_model_id(data).map(|id| (data, id)))
        });

      if let Some((data, id)) = mfr_id {
        let device_identifier = id.to_string();
        info!(
          "Satisfyer Device Identifier (from advertisement): {:?} {}",
          data, device_identifier
        );

        return Ok((
          UserDeviceIdentifier::new(hardware.address(), "satisfyer", &Some(device_identifier)),
          Box::new(SatisfyerInitializer::default()),
        ));
      }
    }

    let result = hardware
      .read_value(&HardwareReadCmd::new(
        SATISFYER_PROTOCOL_UUID,
        Endpoint::RxBLEModel,
        128,
        500,
      ))
      .await?;
    let Some(id) = parse_satisfyer_model_id(result.data()) else {
      warn!(
        "Satisfyer RxBLEModel returned invalid or empty identifier ({:?}) with no manufacturer data; rejecting identification so device can be re-identified when manufacturer data arrives.",
        result.data()
      );
      return Err(ButtplugDeviceError::DeviceConfigurationError(format!(
        "Satisfyer device {} returned invalid model identifier {:?} from RxBLEModel with no manufacturer data",
        hardware.name(),
        result.data()
      )));
    };
    let device_identifier = id.to_string();
    info!(
      "Satisfyer Device Identifier (from RxBLEModel): {:?} {}",
      result.data(),
      device_identifier
    );
    Ok((
      UserDeviceIdentifier::new(hardware.address(), "satisfyer", &Some(device_identifier)),
      Box::new(SatisfyerInitializer::default()),
    ))
  }
}

#[derive(Default)]
pub struct SatisfyerInitializer {}

#[async_trait]
impl ProtocolInitializer for SatisfyerInitializer {
  async fn initialize(
    &mut self,
    hardware: Arc<Hardware>,
    device_definition: &ServerDeviceDefinition,
  ) -> Result<Arc<dyn ProtocolHandler>, ButtplugDeviceError> {
    let msg = HardwareWriteCmd::new(
      &[SATISFYER_PROTOCOL_UUID],
      Endpoint::Command,
      vec![0x01],
      true,
    );
    let info_fut = hardware.write_value(&msg);
    info_fut.await?;

    let feature_count = device_definition
      .features()
      .values()
      .filter(|x| x.has_output())
      .count();

    Ok(Arc::new(Satisfyer::new(feature_count)))
  }
}

pub struct Satisfyer {
  feature_count: usize,
  last_command: Arc<Vec<AtomicU8>>,
}

fn form_command(feature_count: usize, data: Arc<Vec<AtomicU8>>) -> Vec<u8> {
  data[0..feature_count]
    .iter()
    .map(|d| vec![d.load(Ordering::Relaxed); 4])
    .collect::<Vec<Vec<u8>>>()
    .concat()
}

impl Satisfyer {
  fn new(feature_count: usize) -> Self {
    let last_command = Arc::new(
      (0..feature_count)
        .map(|_| AtomicU8::new(0))
        .collect::<Vec<AtomicU8>>(),
    );

    Self {
      feature_count,
      last_command,
    }
  }
}

impl ProtocolHandler for Satisfyer {
  fn keepalive_strategy(&self) -> ProtocolKeepaliveStrategy {
    ProtocolKeepaliveStrategy::RepeatLastPacketStrategyWithTiming(Duration::from_millis(500))
  }

  fn handle_output_vibrate_cmd(
    &self,
    feature_index: u32,
    _feature_id: Uuid,
    speed: u32,
  ) -> Result<Vec<HardwareCommand>, ButtplugDeviceError> {
    self.last_command[feature_index as usize].store(speed as u8, Ordering::Relaxed);
    let data = form_command(self.feature_count, self.last_command.clone());

    Ok(vec![
      HardwareWriteCmd::new(&[SATISFYER_PROTOCOL_UUID], Endpoint::Tx, data, false).into(),
    ])
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::hardware::{
    HardwareEvent,
    HardwareInternal,
    HardwareReading,
    HardwareSubscribeCmd,
    HardwareUnsubscribeCmd,
  };
  use buttplug_server_device_config::BluetoothLESpecifier;
  use futures::future::{self, BoxFuture, FutureExt};
  use std::collections::HashMap;
  use tokio::sync::broadcast;

  struct MockHardwareInternal {
    model_response: Vec<u8>,
    event_sender: broadcast::Sender<HardwareEvent>,
  }

  impl MockHardwareInternal {
    fn new(model_response: Vec<u8>) -> Self {
      let (event_sender, _) = broadcast::channel(16);
      Self {
        model_response,
        event_sender,
      }
    }
  }

  impl HardwareInternal for MockHardwareInternal {
    fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
      self.event_sender.subscribe()
    }

    fn read_value(
      &self,
      msg: &HardwareReadCmd,
    ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
      future::ready(Ok(HardwareReading::new(
        msg.endpoint(),
        &self.model_response,
      )))
      .boxed()
    }

    fn write_value(
      &self,
      _msg: &HardwareWriteCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn subscribe(
      &self,
      _msg: &HardwareSubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }

    fn unsubscribe(
      &self,
      _msg: &HardwareUnsubscribeCmd,
    ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
      future::ready(Ok(())).boxed()
    }
  }

  fn mock_hardware(model_response: Vec<u8>) -> Arc<Hardware> {
    Arc::new(Hardware::new(
      "SF Mono Flex",
      "test-satisfyer-addr",
      &[Endpoint::RxBLEModel, Endpoint::Command, Endpoint::Tx],
      &None,
      false,
      Box::new(MockHardwareInternal::new(model_response)),
    ))
  }

  #[test]
  fn parse_model_id_handles_valid_and_invalid_bytes() {
    assert_eq!(parse_satisfyer_model_id(&[0, 0, 39, 80]), Some(10064));
    assert_eq!(parse_satisfyer_model_id(&[0, 0, 0x27, 0x15]), Some(10005));
    assert_eq!(parse_satisfyer_model_id(&[]), None);
    assert_eq!(parse_satisfyer_model_id(&[0, 0, 0, 0]), None);
    assert_eq!(parse_satisfyer_model_id(&[0, 0, 39]), None);
    assert_eq!(parse_satisfyer_model_id(&[0, 0, 39, 80, 1]), None);
  }

  #[tokio::test]
  async fn identify_uses_advertisement_manufacturer_data() {
    let mut identifier = SatisfyerIdentifier::default();
    let hw = mock_hardware(vec![]);
    let mut mfr_data = HashMap::new();
    mfr_data.insert(SATISFYER_MANUFACTURER_COMPANY_ID, vec![0, 0, 39, 80]);
    let spec = ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      "SF Mono Flex",
      &mfr_data,
      &[],
    ));

    let (device_id, _) = identifier.identify(hw, spec).await.unwrap();
    assert_eq!(device_id.identifier(), &Some("10064".to_owned()));
  }

  #[tokio::test]
  async fn identify_falls_back_to_rxblemodel_when_valid() {
    let mut identifier = SatisfyerIdentifier::default();
    let hw = mock_hardware(vec![0, 0, 0x27, 0x15]);
    let spec = ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      "SF Whatever",
      &HashMap::new(),
      &[],
    ));

    let (device_id, _) = identifier.identify(hw, spec).await.unwrap();
    assert_eq!(device_id.identifier(), &Some("10005".to_owned()));
  }

  #[tokio::test]
  async fn identify_errors_when_no_manufacturer_data_and_empty_rxblemodel() {
    let mut identifier = SatisfyerIdentifier::default();
    let hw = mock_hardware(vec![]);
    let spec = ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      "SF Mono Flex",
      &HashMap::new(),
      &[],
    ));

    let err = identifier.identify(hw, spec).await.err().unwrap();
    assert!(matches!(
      err,
      ButtplugDeviceError::DeviceConfigurationError(_)
    ));
  }

  #[tokio::test]
  async fn identify_falls_back_to_rxblemodel_when_manufacturer_data_is_invalid() {
    let mut identifier = SatisfyerIdentifier::default();
    let hw = mock_hardware(vec![0, 0, 39, 80]);
    let mut mfr_data = HashMap::new();
    mfr_data.insert(SATISFYER_MANUFACTURER_COMPANY_ID, vec![]);
    let spec = ProtocolCommunicationSpecifier::BluetoothLE(BluetoothLESpecifier::new_from_device(
      "SF Mono Flex",
      &mfr_data,
      &[],
    ));

    let (device_id, _) = identifier.identify(hw, spec).await.unwrap();
    assert_eq!(device_id.identifier(), &Some("10064".to_owned()));
  }
}
