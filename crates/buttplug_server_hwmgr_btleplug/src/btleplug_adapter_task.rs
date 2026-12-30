// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use super::btleplug_hardware::BtleplugHardwareConnector;
use btleplug::{
  api::{Central, CentralEvent, Manager as _, Peripheral, ScanFilter},
  platform::{Adapter, Manager, PeripheralId},
};
use buttplug_server::device::hardware::communication::HardwareCommunicationManagerEvent;
use futures::StreamExt;
use std::{
  collections::HashMap,
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  },
  time::Duration,
};
use tokio::{
  select,
  sync::mpsc::{Receiver, Sender},
  time::sleep,
};
use tracing::info_span;
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
pub enum BtleplugAdapterCommand {
  StartScanning,
  StopScanning,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct PeripheralInfo {
  name: Option<String>,
  peripheral_id: PeripheralId,
  manufacturer_data: HashMap<u16, Vec<u8>>,
  services: Vec<Uuid>,
}

fn handle_central_event(
  event: CentralEvent,
  tried_addresses: &mut Vec<PeripheralInfo>,
) -> Option<PeripheralId> {
  match event {
    CentralEvent::DeviceDiscovered(peripheral_id)
    | CentralEvent::DeviceUpdated(peripheral_id)
    | CentralEvent::ManufacturerDataAdvertisement {
      id: peripheral_id, ..
    }
    | CentralEvent::ServicesAdvertisement {
      id: peripheral_id, ..
    } => Some(peripheral_id),
    CentralEvent::ServiceDataAdvertisement {
      id: peripheral_id, ..
    }
    | CentralEvent::RssiUpdate {
      id: peripheral_id, ..
    } => (!tried_addresses
      .iter()
      .any(|info| info.peripheral_id == peripheral_id))
    .then_some(peripheral_id),
    CentralEvent::DeviceDisconnected(peripheral_id) => {
      debug!("BTLEPlug Device disconnected: {:?}", peripheral_id);
      tried_addresses.retain(|info| info.peripheral_id != peripheral_id);
      None
    }
    event => {
      trace!("Unhandled btleplug central event: {:?}", event);
      None
    }
  }
}

pub struct BtleplugAdapterTask {
  event_sender: Sender<HardwareCommunicationManagerEvent>,
  command_receiver: Receiver<BtleplugAdapterCommand>,
  adapter_connected: Arc<AtomicBool>,
  requires_keepalive: bool,
}

impl BtleplugAdapterTask {
  pub fn new(
    event_sender: Sender<HardwareCommunicationManagerEvent>,
    command_receiver: Receiver<BtleplugAdapterCommand>,
    adapter_connected: Arc<AtomicBool>,
    requires_keepalive: bool,
  ) -> Self {
    Self {
      event_sender,
      command_receiver,
      adapter_connected,
      requires_keepalive,
    }
  }

  async fn maybe_add_peripheral(
    &self,
    peripheral_id: &PeripheralId,
    adapter: &Adapter,
    tried_addresses: &mut Vec<PeripheralInfo>,
  ) {
    let peripheral = if let Ok(peripheral) = adapter.peripheral(peripheral_id).await {
      peripheral
    } else {
      error!("Peripheral with address {:?} not found.", peripheral_id);
      return;
    };
    // If a device has no discernable name, we can't do anything with it, just ignore it.
    let properties = if let Ok(Some(properties)) = peripheral.properties().await {
      properties
    } else {
      error!(
        "Cannot retreive peripheral properties for {:?}.",
        peripheral_id
      );
      return;
    };

    let device_name = if let Some(name) = &properties.local_name {
      name.clone()
    } else {
      String::new()
    };

    let peripheral_info = PeripheralInfo {
      name: properties.local_name.clone(),
      peripheral_id: peripheral_id.clone(),
      manufacturer_data: properties.manufacturer_data.clone(),
      services: properties.services.clone(),
    };

    if (!device_name.is_empty() || !properties.services.is_empty())
      && !tried_addresses.contains(&peripheral_info)
    {
      let span = info_span!(
        "btleplug enumeration",
        address = tracing::field::display(format!("{peripheral_id:?}")),
        name = tracing::field::display(&device_name)
      );
      let _enter = span.enter();

      debug!(
        "Found new bluetooth device advertisement: {:?}",
        peripheral_info
      );
      tried_addresses.push(peripheral_info.clone());
      let device_creator = Box::new(BtleplugHardwareConnector::new(
        &device_name,
        &properties.manufacturer_data,
        &properties.services,
        peripheral.clone(),
        adapter.clone(),
        self.requires_keepalive,
      ));
      if self
        .event_sender
        .send(HardwareCommunicationManagerEvent::DeviceFound {
          name: device_name,
          address: format!("{peripheral_id:?}"),
          creator: device_creator,
        })
        .await
        .is_err()
      {
        error!("Device manager receiver dropped, cannot send device found message.");
      }
    } else {
      trace!(
        "Device {} found, no advertised name, ignoring.",
        properties.address
      );
    }
  }

  pub async fn run(&mut self) {
    let manager = match Manager::new().await {
      Ok(mgr) => mgr,
      Err(e) => {
        error!("Error creating btleplug manager: {:?}", e);
        return;
      }
    };

    // Start by assuming we'll find the adapter on the first try. If not, we'll print an error
    // message then loop while trying to find it.
    self.adapter_connected.store(true, Ordering::Relaxed);

    let adapter;

    loop {
      let adapter_found = self.adapter_connected.load(Ordering::Relaxed);
      if !adapter_found {
        sleep(Duration::from_secs(1)).await;
      }
      adapter = match manager.adapters().await {
        Ok(adapters) => {
          if let Some(adapter) = adapters.into_iter().next() {
            info!("Bluetooth LE adapter found.");
            // Bluetooth dongle identification for Windows
            #[cfg(target_os = "windows")]
            {
              use windows::Devices::Bluetooth::BluetoothAdapter;
              let adapter_result = BluetoothAdapter::GetDefaultAsync()
                .expect("If we're here, we got an adapter")
                .await;
              let adapter = adapter_result.expect("Considering infallible at this point");
              let device_id = adapter
                .DeviceId()
                .expect("Considering infallible at this point")
                .to_string_lossy();
              info!("Windows Bluetooth Adapter ID: {:?}", device_id);
              let device_manufacturer = if device_id.contains("VID_0A12") {
                "Cambridge Silicon Radio (CSR)"
              } else if device_id.contains("VID_0A5C") {
                "Broadcom"
              } else if device_id.contains("VID_8087") {
                "Intel"
              } else if device_id.contains("VID_0BDA") {
                "RealTek"
              } else if device_id.contains("VID_0B05") {
                "Asus"
              } else if device_id.contains("VID_13D3") {
                "IMC"
              } else if device_id.contains("VID_10D7") {
                "Actions Semi"
              } else {
                "Unknown Manufacturer"
              };
              info!(
                "Windows Bluetooth Adapter Manufacturer: {}",
                device_manufacturer
              );
            }
            adapter
          } else {
            if adapter_found {
              self.adapter_connected.store(false, Ordering::Relaxed);
              warn!(
                "Bluetooth LE adapter not found, will not be using bluetooth scanning until found. Buttplug will continue polling for the adapter, but no more warning messages will be posted."
              );
            }
            continue;
          }
        }
        Err(e) => {
          if adapter_found {
            self.adapter_connected.store(false, Ordering::Relaxed);
            error!("Error retreiving BTLE adapters: {:?}", e);
          }
          continue;
        }
      };
      break;
    }

    let mut events = adapter
      .events()
      .await
      .expect("Should always be able to retreive stream.");

    let mut tried_addresses = vec![];

    loop {
      let event_fut = events.next();

      select! {
        event = event_fut => {
            if let Some(event) = event {
              if let Some(peripheral_id) = handle_central_event(event, &mut tried_addresses) {
                self.maybe_add_peripheral(&peripheral_id, &adapter, &mut tried_addresses).await;
              }
            } else {
              error!("Event stream closed. Exiting loop.");
              return;
            }
        },
        command = self.command_receiver.recv() => {
          if let Some(cmd) = command {
            match cmd {
              BtleplugAdapterCommand::StartScanning => {
                tried_addresses.clear();
                if let Err(err) = adapter.start_scan(ScanFilter::default()).await {
                  error!("Start scanning request failed. Ensure Bluetooth is enabled and permissions are granted: {}", err);
                }
              }
              BtleplugAdapterCommand::StopScanning => {
                if let Err(err) = adapter.stop_scan().await {
                  error!("Stop scanning request failed: {}", err);
                }
              }
            }
          } else {
            debug!("Command stream closed. Exiting btleplug adapter loop.");
            return;
          }
        }
      }
    }
  }
}

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
mod tests {
  use super::*;
  use btleplug::api::CentralState;

  fn test_peripheral_id(value: u8) -> PeripheralId {
    #[cfg(target_os = "macos")]
    {
      PeripheralId::from(Uuid::from_u128(value as u128))
    }
    #[cfg(target_os = "windows")]
    {
      PeripheralId::from(btleplug::api::BDAddr::from([0, 0, 0, 0, 0, value]))
    }
  }

  fn test_peripheral_info(id: PeripheralId) -> PeripheralInfo {
    PeripheralInfo {
      name: Some("LVS-Edge".to_owned()),
      peripheral_id: id,
      manufacturer_data: HashMap::new(),
      services: vec![],
    }
  }

  #[test]
  fn advertisement_events_trigger_check_after_disconnect() {
    let id = test_peripheral_id(1);
    let other_id = test_peripheral_id(2);
    let mut tried = vec![
      test_peripheral_info(id.clone()),
      test_peripheral_info(other_id.clone()),
    ];

    assert_eq!(
      handle_central_event(
        CentralEvent::RssiUpdate {
          id: id.clone(),
          rssi: -50,
        },
        &mut tried
      ),
      None
    );
    assert_eq!(
      handle_central_event(
        CentralEvent::ServiceDataAdvertisement {
          id: id.clone(),
          service_data: HashMap::new(),
        },
        &mut tried
      ),
      None
    );

    assert_eq!(
      handle_central_event(CentralEvent::DeviceDisconnected(id.clone()), &mut tried),
      None
    );
    assert_eq!(tried.len(), 1);
    assert_eq!(tried[0].peripheral_id, other_id);

    assert_eq!(
      handle_central_event(
        CentralEvent::RssiUpdate {
          id: id.clone(),
          rssi: -45,
        },
        &mut tried
      ),
      Some(id.clone())
    );
    assert_eq!(
      handle_central_event(
        CentralEvent::ServiceDataAdvertisement {
          id: id.clone(),
          service_data: HashMap::new(),
        },
        &mut tried
      ),
      Some(id.clone())
    );
    assert_eq!(
      handle_central_event(
        CentralEvent::ManufacturerDataAdvertisement {
          id: id.clone(),
          manufacturer_data: HashMap::new(),
        },
        &mut tried
      ),
      Some(id.clone())
    );
    assert_eq!(
      handle_central_event(
        CentralEvent::ServicesAdvertisement {
          id: id.clone(),
          services: vec![],
        },
        &mut tried
      ),
      Some(id)
    );
  }

  #[test]
  fn discovery_and_property_events_always_trigger_check() {
    let id = test_peripheral_id(1);
    let mut tried = vec![test_peripheral_info(id.clone())];

    assert_eq!(
      handle_central_event(CentralEvent::DeviceDiscovered(id.clone()), &mut tried),
      Some(id.clone())
    );
    assert_eq!(
      handle_central_event(CentralEvent::DeviceUpdated(id.clone()), &mut tried),
      Some(id.clone())
    );
    assert_eq!(
      handle_central_event(
        CentralEvent::ManufacturerDataAdvertisement {
          id: id.clone(),
          manufacturer_data: HashMap::new(),
        },
        &mut tried
      ),
      Some(id.clone())
    );
    assert_eq!(
      handle_central_event(
        CentralEvent::ServicesAdvertisement {
          id: id.clone(),
          services: vec![],
        },
        &mut tried
      ),
      Some(id)
    );
  }

  #[test]
  fn non_advertisement_events_are_ignored() {
    let id = test_peripheral_id(1);
    let mut tried = vec![];

    assert_eq!(
      handle_central_event(CentralEvent::DeviceConnected(id), &mut tried),
      None
    );
    assert_eq!(
      handle_central_event(
        CentralEvent::StateUpdate(CentralState::PoweredOn),
        &mut tried
      ),
      None
    );
  }

  #[test]
  fn disconnect_removes_all_entries_for_peripheral() {
    let id = test_peripheral_id(1);
    let other_id = test_peripheral_id(2);
    let mut second_info = test_peripheral_info(id.clone());
    second_info.name = Some("LVS-Edge-2".to_owned());
    let mut tried = vec![
      test_peripheral_info(id.clone()),
      second_info,
      test_peripheral_info(other_id.clone()),
    ];

    handle_central_event(CentralEvent::DeviceDisconnected(id), &mut tried);

    assert_eq!(tried.len(), 1);
    assert_eq!(tried[0].peripheral_id, other_id);
  }
}
