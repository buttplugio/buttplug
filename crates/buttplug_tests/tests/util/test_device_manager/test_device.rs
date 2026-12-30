// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server::device::hardware::{
  Hardware,
  HardwareCommand,
  HardwareConnector,
  HardwareEvent,
  HardwareInternal,
  HardwareReadCmd,
  HardwareReading,
  HardwareSpecializer,
  HardwareSubscribeCmd,
  HardwareUnsubscribeCmd,
  HardwareWriteCmd,
};
use buttplug_server_device_config::{
  DeviceDefinitionSelection,
  Endpoint,
  ProtocolCommunicationSpecifier,
  SDL_PROTOCOL_NAME,
};

use async_trait::async_trait;
use dashmap::DashSet;
use futures::future::{self, BoxFuture, FutureExt};
use serde::{Deserialize, Serialize};
use std::{
  collections::{HashSet, VecDeque},
  fmt::{self, Debug},
  sync::Arc,
  time::Duration,
};
use tokio::sync::{Mutex, broadcast, mpsc};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TestHardwareNotification {
  endpoint: Endpoint,
  data: Vec<u8>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum TestHardwareEvent {
  // Values to be emitted from subscriptions
  Notifications(Vec<TestHardwareNotification>),
  // Values to be emitted when calls to ReadValue happen
  Reads(Vec<TestHardwareNotification>),
  Disconnect,
}

pub struct TestHardwareConnector {
  specifier: ProtocolCommunicationSpecifier,
  hardware: Option<TestDevice>,
  sdl_selection: Option<String>,
  allowed_endpoints: Option<Vec<Endpoint>>,
}

impl TestHardwareConnector {
  #[allow(dead_code)]
  pub fn new(specifier: ProtocolCommunicationSpecifier, hardware: TestDevice) -> Self {
    Self {
      specifier,
      hardware: Some(hardware),
      sdl_selection: None,
      allowed_endpoints: None,
    }
  }

  pub fn with_sdl_selection(mut self, selection: Option<String>) -> Self {
    self.sdl_selection = selection;
    self
  }

  pub fn with_endpoints(mut self, endpoints: Option<Vec<Endpoint>>) -> Self {
    self.allowed_endpoints = endpoints;
    self
  }
}

impl Debug for TestHardwareConnector {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("TestHardwareCreator")
      .field("specifier", &self.specifier)
      .finish()
  }
}

#[async_trait]
impl HardwareConnector for TestHardwareConnector {
  fn specifier(&self) -> ProtocolCommunicationSpecifier {
    self.specifier.clone()
  }

  async fn connect(&mut self) -> Result<Box<dyn HardwareSpecializer>, ButtplugDeviceError> {
    Ok(Box::new(TestHardwareSpecializer::new(
      self.hardware.take().expect("Test"),
      self.sdl_selection.take(),
      self.allowed_endpoints.take(),
    )))
  }
}

pub struct TestHardwareSpecializer {
  hardware: Option<TestDevice>,
  sdl_selection: Option<String>,
  allowed_endpoints: Option<Vec<Endpoint>>,
}

impl TestHardwareSpecializer {
  fn new(
    hardware: TestDevice,
    sdl_selection: Option<String>,
    allowed_endpoints: Option<Vec<Endpoint>>,
  ) -> Self {
    Self {
      hardware: Some(hardware),
      sdl_selection,
      allowed_endpoints,
    }
  }
}

#[async_trait]
impl HardwareSpecializer for TestHardwareSpecializer {
  async fn specialize(
    &mut self,
    specifiers: &[ProtocolCommunicationSpecifier],
  ) -> Result<Hardware, ButtplugDeviceError> {
    let mut device = self.hardware.take().expect("Test");
    let mut endpoints = vec![];
    let mut definition_selection = None;
    if let Some(ProtocolCommunicationSpecifier::BluetoothLE(btle)) = specifiers
      .iter()
      .find(|x| matches!(x, ProtocolCommunicationSpecifier::BluetoothLE(_)))
    {
      for endpoint_map in btle.services().values() {
        for endpoint in endpoint_map.keys() {
          if self
            .allowed_endpoints
            .as_ref()
            .is_none_or(|allowed| allowed.contains(endpoint))
          {
            device.add_endpoint(endpoint);
            endpoints.push(*endpoint);
          }
        }
      }
    } else if let Some(ProtocolCommunicationSpecifier::SdlGamepad(_)) = specifiers
      .iter()
      .find(|x| matches!(x, ProtocolCommunicationSpecifier::SdlGamepad(_)))
    {
      // SDL gamepad hardware exposes Tx for rumble writes and Rx for battery reads.
      device.add_endpoint(&Endpoint::Tx);
      endpoints.push(Endpoint::Tx);
      device.add_endpoint(&Endpoint::Rx);
      endpoints.push(Endpoint::Rx);
      definition_selection = self.sdl_selection.as_deref().map(|selection| {
        DeviceDefinitionSelection::new(SDL_PROTOCOL_NAME, Some(selection), &device.name())
      });
    }
    let hardware = Hardware::new(
      &device.name(),
      &device.address(),
      &endpoints,
      // Add slight delay for protocols with multiple messages.
      &Some(Duration::from_millis(1)),
      false,
      Box::new(device),
    );
    Ok(if let Some(selection) = definition_selection {
      hardware.with_definition_selection(selection)
    } else {
      hardware
    })
  }
}

pub struct TestDeviceChannelHost {
  pub sender: mpsc::Sender<TestHardwareEvent>,
  pub receiver: mpsc::Receiver<HardwareCommand>,
}

pub struct TestDeviceChannelDevice {
  pub sender: mpsc::Sender<HardwareCommand>,
  pub receiver: mpsc::Receiver<TestHardwareEvent>,
}

pub fn new_device_channel() -> (TestDeviceChannelHost, TestDeviceChannelDevice) {
  let (host_sender, device_receiver) = mpsc::channel(256);
  let (device_sender, host_receiver) = mpsc::channel(256);
  (
    TestDeviceChannelHost {
      sender: host_sender,
      receiver: host_receiver,
    },
    TestDeviceChannelDevice {
      sender: device_sender,
      receiver: device_receiver,
    },
  )
}

pub struct TestDevice {
  name: String,
  address: String,
  endpoints: HashSet<Endpoint>,
  test_device_channel: mpsc::Sender<HardwareCommand>,
  event_sender: broadcast::Sender<HardwareEvent>,
  subscribed_endpoints: Arc<DashSet<Endpoint>>,
  read_data: Arc<Mutex<VecDeque<HardwareReading>>>,
  fail_disconnect: bool,
}

impl TestDevice {
  #[allow(dead_code)]
  pub fn new(
    name: &str,
    address: &str,
    test_device_channel: TestDeviceChannelDevice,
    fail_disconnect: bool,
  ) -> Self {
    let (event_sender, _) = broadcast::channel(256);

    let event_sender_clone = event_sender.clone();
    let address_clone = address.to_owned();
    let (command_sender, mut receiver) = (test_device_channel.sender, test_device_channel.receiver);
    let subscribed_endpoints = Arc::new(DashSet::new());
    let subscribed_endpoints_clone = subscribed_endpoints.clone();
    let read_data = Arc::new(Mutex::new(VecDeque::new()));
    let read_data_clone = read_data.clone();
    buttplug_core::spawn!(async move {
      while let Some(event) = receiver.recv().await {
        match event {
          TestHardwareEvent::Disconnect => {
            event_sender_clone
              .send(HardwareEvent::Disconnected(address_clone.clone()))
              .expect("Test");
          }
          TestHardwareEvent::Notifications(notifications) => {
            for notification in notifications {
              if subscribed_endpoints_clone.contains(&notification.endpoint) {
                event_sender_clone
                  .send(HardwareEvent::Notification(
                    address_clone.clone(),
                    notification.endpoint,
                    notification.data.clone(),
                  ))
                  .expect("Test");
              }
            }
          }
          TestHardwareEvent::Reads(events) => {
            let mut guard = read_data_clone.lock().await;
            for read in events {
              guard.push_front(HardwareReading::new(read.endpoint, &read.data));
            }
          }
        }
      }
    });

    Self {
      name: name.to_owned(),
      address: address.to_owned(),
      endpoints: HashSet::new(),
      test_device_channel: command_sender,
      event_sender,
      subscribed_endpoints,
      read_data,
      fail_disconnect,
    }
  }

  pub fn add_endpoint(&mut self, endpoint: &Endpoint) {
    self.endpoints.insert(*endpoint);
  }

  pub fn name(&self) -> String {
    self.name.clone()
  }

  pub fn address(&self) -> String {
    self.address.clone()
  }

  fn send_command(
    &self,
    data_command: HardwareCommand,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    let sender = self.test_device_channel.clone();
    async move {
      sender.send(data_command).await.unwrap();
      Ok(())
    }
    .boxed()
  }
}

impl HardwareInternal for TestDevice {
  fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
    self.event_sender.subscribe()
  }

  fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    let sender = self.event_sender.clone();
    let address = self.address.clone();
    let fail_disconnect = self.fail_disconnect;
    async move {
      sender
        .send(HardwareEvent::Disconnected(address))
        .expect("Test");
      if fail_disconnect {
        Err(ButtplugDeviceError::DeviceConnectionError(
          "test disconnect failure".to_owned(),
        ))
      } else {
        Ok(())
      }
    }
    .boxed()
  }

  fn read_value(
    &self,
    msg: &HardwareReadCmd,
  ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
    let reads = self.read_data.clone();
    let msg = *msg;
    async move {
      let mut count = 0;
      loop {
        if count == 5 {
          panic!("Not getting expected read in time!");
        }
        {
          if !reads.lock().await.is_empty() {
            break;
          }
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        count += 1;
      }
      let read_msg = reads.lock().await.pop_back().unwrap();
      if *read_msg.endpoint() != msg.endpoint() {
        Err(ButtplugDeviceError::DeviceCommunicationError(format!(
          "Read endpoint {} while expecting endpoint {}",
          read_msg.endpoint(),
          msg.endpoint()
        )))
      } else {
        Ok(read_msg)
      }
    }
    .boxed()
  }

  fn write_value(
    &self,
    msg: &HardwareWriteCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    if !self.endpoints.contains(&msg.endpoint()) {
      return future::ready(Err(ButtplugDeviceError::InvalidEndpoint(
        msg.endpoint().to_string(),
      )))
      .boxed();
    }
    self.send_command(msg.clone().into())
  }

  fn subscribe(
    &self,
    msg: &HardwareSubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    if !self.endpoints.contains(&msg.endpoint()) {
      return future::ready(Err(ButtplugDeviceError::InvalidEndpoint(
        msg.endpoint().to_string(),
      )))
      .boxed();
    }
    self.subscribed_endpoints.insert(msg.endpoint());
    self.send_command((*msg).into())
  }

  fn unsubscribe(
    &self,
    msg: &HardwareUnsubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    if !self.endpoints.contains(&msg.endpoint()) {
      return future::ready(Err(ButtplugDeviceError::InvalidEndpoint(
        msg.endpoint().to_string(),
      )))
      .boxed();
    }
    self.subscribed_endpoints.remove(&msg.endpoint());
    self.send_command((*msg).into())
  }
}
