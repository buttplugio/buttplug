// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use std::{sync::Arc, time::Duration};

use super::SerialPortHardwareConnector;
use async_trait::async_trait;
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server::device::hardware::communication::{
  HardwareCommunicationManager,
  HardwareCommunicationManagerBuilder,
  HardwareCommunicationManagerEvent,
  TimedRetryCommunicationManager,
  TimedRetryCommunicationManagerImpl,
};
use buttplug_server_device_config::{DeviceConfigurationManager, ProtocolCommunicationSpecifier};
use serialport::available_ports;
use tokio::sync::mpsc::Sender;

#[derive(Default, Clone)]
pub struct SerialPortCommunicationManagerBuilder {
  device_configuration_manager: Option<Arc<DeviceConfigurationManager>>,
}

impl SerialPortCommunicationManagerBuilder {
  pub fn device_configuration_manager(mut self, dcm: Arc<DeviceConfigurationManager>) -> Self {
    self.device_configuration_manager = Some(dcm);
    self
  }
}

impl HardwareCommunicationManagerBuilder for SerialPortCommunicationManagerBuilder {
  fn finish(
    &mut self,
    sender: Sender<HardwareCommunicationManagerEvent>,
  ) -> Box<dyn HardwareCommunicationManager> {
    Box::new(TimedRetryCommunicationManager::new(
      SerialPortCommunicationManager::new(sender, self.device_configuration_manager.clone()),
    ))
  }
}

pub struct SerialPortCommunicationManager {
  sender: Sender<HardwareCommunicationManagerEvent>,
  device_configuration_manager: Option<Arc<DeviceConfigurationManager>>,
}

impl SerialPortCommunicationManager {
  fn new(
    sender: Sender<HardwareCommunicationManagerEvent>,
    device_configuration_manager: Option<Arc<DeviceConfigurationManager>>,
  ) -> Self {
    trace!("Serial port created.");
    Self {
      sender,
      device_configuration_manager,
    }
  }

  fn has_configured_serial_ports(&self) -> bool {
    let Some(dcm) = &self.device_configuration_manager else {
      return true;
    };

    let is_concrete_serial = |spec: &ProtocolCommunicationSpecifier| {
      matches!(
        spec,
        ProtocolCommunicationSpecifier::Serial(s)
          if !s.port().is_empty() && s.port() != "default"
      )
    };

    if dcm
      .base_communication_specifiers()
      .values()
      .flatten()
      .any(is_concrete_serial)
    {
      return true;
    }

    dcm
      .user_communication_specifiers()
      .iter()
      .any(|entry| entry.value().iter().any(is_concrete_serial))
  }
}

#[async_trait]
impl TimedRetryCommunicationManagerImpl for SerialPortCommunicationManager {
  fn name(&self) -> &'static str {
    "SerialPortCommunicationManager"
  }

  fn rescan_wait_duration(&self) -> Duration {
    Duration::from_secs(5)
  }

  async fn scan(&self) -> Result<(), ButtplugDeviceError> {
    if !self.can_scan() {
      trace!("No concrete serial port specifiers configured, skipping serial port scan.");
      return Ok(());
    }
    trace!("Serial port manager scanning for devices.");
    match available_ports() {
      Ok(ports) => {
        debug!("Got {} serial ports back", ports.len());
        for p in ports {
          trace!(
            "Sending serial port {:?} for possible device connection.",
            p
          );
          if self
            .sender
            .send(HardwareCommunicationManagerEvent::DeviceFound {
              name: format!("Serial Port Device {}", p.port_name),
              address: p.port_name.clone(),
              creator: Box::new(SerialPortHardwareConnector::new(&p)),
            })
            .await
            .is_err()
          {
            debug!("Device manager disappeared, exiting.");
            break;
          }
        }
      }
      Err(_) => {
        trace!("No serial ports found");
      }
    }
    Ok(())
  }

  fn can_scan(&self) -> bool {
    self.has_configured_serial_ports()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use buttplug_server_device_config::{
    DeviceConfigurationManagerBuilder,
    SerialSpecifier,
    load_protocol_configs,
  };
  use tokio::sync::mpsc;

  #[test]
  fn can_scan_defaults_to_true_without_dcm() {
    let (tx, _rx) = mpsc::channel(1);
    let mgr = SerialPortCommunicationManager::new(tx, None);
    assert!(mgr.can_scan());
  }

  #[test]
  fn can_scan_false_when_only_default_serial_specifiers_exist() {
    let (tx, _rx) = mpsc::channel(1);
    let dcm = Arc::new(
      load_protocol_configs(&None, &None, false)
        .unwrap()
        .finish()
        .unwrap(),
    );
    let mgr = SerialPortCommunicationManager::new(tx, Some(dcm));
    assert!(!mgr.can_scan());
  }

  #[test]
  fn can_scan_tracks_runtime_user_serial_specifiers() {
    let (tx, _rx) = mpsc::channel(1);
    let dcm = Arc::new(
      load_protocol_configs(&None, &None, false)
        .unwrap()
        .finish()
        .unwrap(),
    );
    let mgr = SerialPortCommunicationManager::new(tx, Some(dcm.clone()));
    assert!(!mgr.can_scan());

    let spec = ProtocolCommunicationSpecifier::Serial(SerialSpecifier::new(
      "/dev/ttyUSB0",
      115200,
      8,
      1,
      'N',
    ));
    dcm
      .add_user_communication_specifier("tcode-v03", &spec)
      .unwrap();
    assert!(mgr.can_scan());

    dcm.remove_user_communication_specifier("tcode-v03", &spec);
    assert!(!mgr.can_scan());
  }

  #[test]
  fn can_scan_true_with_concrete_base_serial_specifier() {
    let (tx, _rx) = mpsc::channel(1);
    let mut builder = DeviceConfigurationManagerBuilder::default();
    builder.communication_specifier(
      "tcode-v03",
      &[ProtocolCommunicationSpecifier::Serial(
        SerialSpecifier::new("COM3", 115200, 8, 1, 'N'),
      )],
    );
    let dcm = Arc::new(builder.finish().unwrap());
    let mgr = SerialPortCommunicationManager::new(tx, Some(dcm));
    assert!(mgr.can_scan());
  }
}
