// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use async_trait::async_trait;
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server::device::hardware::{
  Hardware,
  HardwareConnector,
  HardwareEvent,
  HardwareInternal,
  HardwareReadCmd,
  HardwareReading,
  HardwareSpecializer,
  HardwareSubscribeCmd,
  HardwareUnsubscribeCmd,
  HardwareWriteCmd,
  communication::HardwareSpecificError,
};
use buttplug_server_device_config::{Endpoint, ProtocolCommunicationSpecifier, SerialSpecifier};
use futures::future;
use futures::{FutureExt, future::BoxFuture};
use serialport::{SerialPort, SerialPortInfo};
use std::{
  fmt::{self, Debug},
  io::ErrorKind,
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  },
  thread,
  time::Duration,
};
use tokio::sync::{Mutex, broadcast, mpsc};
use tokio_util::sync::CancellationToken;

pub struct SerialPortHardwareConnector {
  specifier: ProtocolCommunicationSpecifier,
  port_info: SerialPortInfo,
}

impl SerialPortHardwareConnector {
  pub fn new(port_info: &SerialPortInfo) -> Self {
    Self {
      specifier: ProtocolCommunicationSpecifier::Serial(SerialSpecifier::new_from_name(
        &port_info.port_name,
      )),
      port_info: port_info.clone(),
    }
  }
}

impl Debug for SerialPortHardwareConnector {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("SerialPortHardwareCreator")
      .field("port_info", &self.port_info)
      .finish()
  }
}

#[async_trait]
impl HardwareConnector for SerialPortHardwareConnector {
  fn specifier(&self) -> ProtocolCommunicationSpecifier {
    self.specifier.clone()
  }

  async fn connect(&mut self) -> Result<Box<dyn HardwareSpecializer>, ButtplugDeviceError> {
    Ok(Box::new(SerialPortHardwareSpecialzier::new(
      &self.port_info,
    )))
  }
}

pub struct SerialPortHardwareSpecialzier {
  port_info: SerialPortInfo,
}

impl SerialPortHardwareSpecialzier {
  pub fn new(port_info: &SerialPortInfo) -> Self {
    Self {
      port_info: port_info.clone(),
    }
  }
}

#[async_trait]
impl HardwareSpecializer for SerialPortHardwareSpecialzier {
  // For serial, connection happens during specialize because we can't find the port until we have
  // the protocol def.
  async fn specialize(
    &mut self,
    specifiers: &[ProtocolCommunicationSpecifier],
  ) -> Result<Hardware, ButtplugDeviceError> {
    let hardware_internal = SerialPortHardware::try_create(&self.port_info, specifiers).await?;
    let hardware = Hardware::new(
      &self.port_info.port_name,
      &self.port_info.port_name,
      &[Endpoint::Rx, Endpoint::Tx],
      &None,
      false,
      Box::new(hardware_internal),
    );
    Ok(hardware)
  }
}

fn serial_write_thread(mut port: Box<dyn SerialPort>, receiver: mpsc::Receiver<Vec<u8>>) {
  let mut recv = receiver;
  // Instead of waiting on a token here, we'll expect that we'll break on our
  // channel going away.
  //
  // This is a blocking recv so we don't have to worry about the port.
  while let Some(v) = recv.blocking_recv() {
    if let Err(err) = port.write_all(&v) {
      warn!("Cannot write data to serial port, exiting thread: {}", err);
      return;
    }
  }
}

fn is_transient_io_error(kind: ErrorKind) -> bool {
  matches!(
    kind,
    ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::WouldBlock
  )
}

fn serial_read_thread(
  mut port: Box<dyn SerialPort>,
  sender: mpsc::Sender<Vec<u8>>,
  token: CancellationToken,
) {
  while !token.is_cancelled() {
    // TODO This is probably too small
    let mut buf: [u8; 1024] = [0; 1024];
    match port.bytes_to_read() {
      Ok(read_len) => {
        if read_len == 0 {
          thread::sleep(Duration::from_millis(10));
          continue;
        }
        match port.read(&mut buf) {
          Ok(0) => {
            thread::sleep(Duration::from_millis(10));
            continue;
          }
          Ok(len) => {
            trace!("Got {} serial bytes", len);
            if sender.blocking_send(buf[0..len].to_vec()).is_err() {
              error!("Serial port implementation disappeared, exiting read thread.");
              break;
            }
          }
          Err(e) if is_transient_io_error(e.kind()) => {
            thread::sleep(Duration::from_millis(10));
            continue;
          }
          Err(e) => {
            warn!(
              "Fatal error reading from serial port, breaking out of read loop: {:?}",
              e
            );
            break;
          }
        }
      }
      Err(e) => {
        if matches!(e.kind(), serialport::ErrorKind::Io(kind) if is_transient_io_error(kind)) {
          warn!("Transient error reading from serial port: {:?}", e);
          thread::sleep(Duration::from_millis(10));
          continue;
        }
        info!(
          "Serial device gone or unrecoverable error ({:?}), breaking out of read loop.",
          e
        );
        break;
      }
    }
  }
}

pub struct SerialPortHardware {
  address: String,
  port_receiver: Arc<Mutex<mpsc::Receiver<Vec<u8>>>>,
  port_sender: mpsc::Sender<Vec<u8>>,
  connected: Arc<AtomicBool>,
  device_event_sender: broadcast::Sender<HardwareEvent>,
  // TODO These aren't actually read, do we need to hold them?
  _read_thread: thread::JoinHandle<()>,
  _write_thread: thread::JoinHandle<()>,
  _port: Arc<Mutex<Box<dyn SerialPort>>>,
  thread_cancellation_token: CancellationToken,
}

impl SerialPortHardware {
  pub async fn try_create(
    port_info: &SerialPortInfo,
    specifiers: &[ProtocolCommunicationSpecifier],
  ) -> Result<Self, ButtplugDeviceError> {
    let (device_event_sender, _) = broadcast::channel(256);
    // If we've gotten this far, we can expect we have a serial port definition.
    let mut port_def = None;
    for specifier in specifiers {
      if let ProtocolCommunicationSpecifier::Serial(serial) = specifier
        && port_info.port_name == *serial.port()
      {
        port_def = Some(serial.clone());
        break;
      }
    }
    let port_def = port_def.expect("We'll always have a port definition by this point");

    // This seems like it should be a oneshot, but there's no way to await a
    // value on those?
    let (port_sender, mut port_receiver) = mpsc::channel(1);
    // Mostly just feeling lazy here and don't wanna do the enum conversions.
    /*
    settings.stop_bits = port_def.stop_bits;
    settings.data_bits = port_def.data_bits;
    settings.parity = port_def.parity;
    */
    // TODO for now, assume 8/N/1. Not really sure when/if this would ever change.
    let port_name = port_info.port_name.clone();
    let port_name_clone = port_name.clone();

    thread::Builder::new()
      .name("Serial Port Connection Thread".to_string())
      .spawn(move || {
        debug!("Starting serial port connection thread for {}", port_name);
        let port_result = serialport::new(&port_name, *port_def.baud_rate())
          .timeout(Duration::from_millis(100))
          .open();
        if port_sender.blocking_send(port_result)
          .is_err() {
            warn!("Serial port open thread did not return before serial device was dropped. Dropping port.");
          }
        debug!("Exiting serial port connection thread for {}", port_name);
      })
      .expect("Thread creation should always succeed.");

    let port = port_receiver
      .recv()
      .await
      .expect("This will always be a Some value, we're just blocking for bringup")
      .map_err(|e| {
        error!("Serial port recv creation error: {:?}", e);
        ButtplugDeviceError::DeviceSpecificError(
          HardwareSpecificError::HardwareSpecificError("Serial".to_owned(), e.to_string())
            .to_string(),
        )
      })?;
    debug!("Serial port received from thread.");
    let (writer_sender, writer_receiver) = mpsc::channel(256);
    let (reader_sender, reader_receiver) = mpsc::channel(256);

    let connected = Arc::new(AtomicBool::new(true));
    let token = CancellationToken::new();
    let read_token = token.child_token();
    let read_port = (*port)
      .try_clone()
      .expect("Should always be able to clone port");
    let connected_clone = connected.clone();
    let event_stream_clone = device_event_sender.clone();
    let read_thread = thread::Builder::new()
      .name("Serial Reader Thread".to_string())
      .spawn(move || {
        serial_read_thread(read_port, reader_sender, read_token);
        connected_clone.store(false, Ordering::Relaxed);
        if event_stream_clone.receiver_count() != 0
          && let Err(err) = event_stream_clone.send(HardwareEvent::Disconnected(format!(
            "{:?}",
            &port_name_clone
          )))
        {
          error!(
            "Cannot send notification, device object disappeared: {:?}",
            err
          );
        }
      })
      .expect("Should always be able to create thread");

    let write_port = (*port)
      .try_clone()
      .expect("Should always be able to clone port");
    let write_thread = thread::Builder::new()
      .name("Serial Writer Thread".to_string())
      .spawn(move || {
        serial_write_thread(write_port, writer_receiver);
      })
      .expect("Should always be able to create thread");

    Ok(Self {
      address: port
        .name()
        .unwrap_or_else(|| "Default Serial Port Device (No Name Given)".to_owned()),
      _read_thread: read_thread,
      _write_thread: write_thread,
      port_receiver: Arc::new(Mutex::new(reader_receiver)),
      port_sender: writer_sender,
      _port: Arc::new(Mutex::new(port)),
      connected,
      device_event_sender,
      thread_cancellation_token: token,
    })
  }
}

impl HardwareInternal for SerialPortHardware {
  fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
    self.device_event_sender.subscribe()
  }

  fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    let connected = self.connected.clone();
    let token = self.thread_cancellation_token.clone();
    async move {
      connected.store(false, Ordering::Relaxed);
      token.cancel();
      Ok(())
    }
    .boxed()
  }

  fn read_value(
    &self,
    _msg: &HardwareReadCmd,
  ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
    // TODO Should check endpoint validity and length requirements
    let receiver = self.port_receiver.clone();
    async move {
      let mut recv_mut = receiver.lock().await;
      Ok(HardwareReading::new(
        Endpoint::Rx,
        &recv_mut
          .recv()
          .now_or_never()
          .unwrap_or_else(|| Some(vec![]))
          .expect("Always set to Some before unwrapping."),
      ))
    }
    .boxed()
  }

  fn write_value(
    &self,
    msg: &HardwareWriteCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    let sender = self.port_sender.clone();
    let data = msg.data().clone();
    // TODO Should check endpoint validity
    async move {
      if sender.send(data).await.is_err() {
        warn!("Tasks should exist if we get here, but may not if we're shutting down");
      }
      Ok(())
    }
    .boxed()
  }

  fn subscribe(
    &self,
    _msg: &HardwareSubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    // TODO Should check endpoint validity
    let data_receiver = self.port_receiver.clone();
    let event_sender = self.device_event_sender.clone();
    let address = self.address.clone();
    async move {
      buttplug_core::spawn!("SerialPortHardware subscription", async move {
        // TODO There's only one subscribable endpoint on a serial port, so we
        // should check to make sure we don't have multiple subscriptions so we
        // don't deadlock.
        let mut data_receiver_mut = data_receiver.lock().await;
        loop {
          match data_receiver_mut.recv().await {
            Some(data) => {
              info!("Got serial data! {:?}", data);
              event_sender
                .send(HardwareEvent::Notification(
                  address.clone(),
                  Endpoint::Tx,
                  data,
                ))
                .expect("As long as we're subscribed we should have a listener");
            }
            None => {
              info!("Data channel closed, ending serial listener task");
              break;
            }
          }
        }
      });
      Ok(())
    }
    .boxed()
  }

  fn unsubscribe(
    &self,
    _msg: &HardwareUnsubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    future::ready(Err(ButtplugDeviceError::UnhandledCommand(
      "Serial port does not support unsubscribe".to_owned(),
    )))
    .boxed()
  }
}

impl Drop for SerialPortHardware {
  fn drop(&mut self) {
    self.thread_cancellation_token.cancel();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serialport::{ClearBuffer, DataBits, FlowControl, Parity, StopBits};
  use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::Mutex as StdMutex,
  };

  struct MockSerialPort {
    bytes_to_read_results: StdMutex<VecDeque<serialport::Result<u32>>>,
    read_results: StdMutex<VecDeque<io::Result<Vec<u8>>>>,
  }

  impl MockSerialPort {
    fn new(
      bytes_to_read_results: Vec<serialport::Result<u32>>,
      read_results: Vec<io::Result<Vec<u8>>>,
    ) -> Self {
      Self {
        bytes_to_read_results: StdMutex::new(bytes_to_read_results.into()),
        read_results: StdMutex::new(read_results.into()),
      }
    }
  }

  impl Read for MockSerialPort {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
      match self.read_results.lock().unwrap().pop_front() {
        Some(Ok(data)) => {
          let len = data.len().min(buf.len());
          buf[..len].copy_from_slice(&data[..len]);
          Ok(len)
        }
        Some(Err(e)) => Err(e),
        None => Err(io::Error::new(ErrorKind::Other, "eof")),
      }
    }
  }

  impl Write for MockSerialPort {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
      Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
      Ok(())
    }
  }

  impl SerialPort for MockSerialPort {
    fn name(&self) -> Option<String> {
      Some("mock".to_owned())
    }
    fn baud_rate(&self) -> serialport::Result<u32> {
      Ok(115200)
    }
    fn data_bits(&self) -> serialport::Result<DataBits> {
      Ok(DataBits::Eight)
    }
    fn flow_control(&self) -> serialport::Result<FlowControl> {
      Ok(FlowControl::None)
    }
    fn parity(&self) -> serialport::Result<Parity> {
      Ok(Parity::None)
    }
    fn stop_bits(&self) -> serialport::Result<StopBits> {
      Ok(StopBits::One)
    }
    fn timeout(&self) -> Duration {
      Duration::from_millis(100)
    }
    fn set_baud_rate(&mut self, _: u32) -> serialport::Result<()> {
      Ok(())
    }
    fn set_data_bits(&mut self, _: DataBits) -> serialport::Result<()> {
      Ok(())
    }
    fn set_flow_control(&mut self, _: FlowControl) -> serialport::Result<()> {
      Ok(())
    }
    fn set_parity(&mut self, _: Parity) -> serialport::Result<()> {
      Ok(())
    }
    fn set_stop_bits(&mut self, _: StopBits) -> serialport::Result<()> {
      Ok(())
    }
    fn set_timeout(&mut self, _: Duration) -> serialport::Result<()> {
      Ok(())
    }
    fn write_request_to_send(&mut self, _: bool) -> serialport::Result<()> {
      Ok(())
    }
    fn write_data_terminal_ready(&mut self, _: bool) -> serialport::Result<()> {
      Ok(())
    }
    fn read_clear_to_send(&mut self) -> serialport::Result<bool> {
      Ok(false)
    }
    fn read_data_set_ready(&mut self) -> serialport::Result<bool> {
      Ok(false)
    }
    fn read_ring_indicator(&mut self) -> serialport::Result<bool> {
      Ok(false)
    }
    fn read_carrier_detect(&mut self) -> serialport::Result<bool> {
      Ok(false)
    }
    fn bytes_to_read(&self) -> serialport::Result<u32> {
      self
        .bytes_to_read_results
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or_else(|| {
          Err(serialport::Error::new(
            serialport::ErrorKind::Io(ErrorKind::Other),
            "Input/output error",
          ))
        })
    }
    fn bytes_to_write(&self) -> serialport::Result<u32> {
      Ok(0)
    }
    fn clear(&self, _: ClearBuffer) -> serialport::Result<()> {
      Ok(())
    }
    fn try_clone(&self) -> serialport::Result<Box<dyn SerialPort>> {
      Err(serialport::Error::new(
        serialport::ErrorKind::Unknown,
        "clone not supported",
      ))
    }
    fn set_break(&self) -> serialport::Result<()> {
      Ok(())
    }
    fn clear_break(&self) -> serialport::Result<()> {
      Ok(())
    }
  }

  #[test]
  fn serial_read_thread_exits_on_io_error_from_bytes_to_read() {
    let port = Box::new(MockSerialPort::new(
      vec![Err(serialport::Error::new(
        serialport::ErrorKind::Io(ErrorKind::Other),
        "Input/output error",
      ))],
      vec![],
    ));
    let (tx, _rx) = mpsc::channel(4);
    let token = CancellationToken::new();

    let handle = thread::spawn(move || serial_read_thread(port, tx, token));
    handle
      .join()
      .expect("serial_read_thread should exit cleanly on IO error");
  }

  #[test]
  fn serial_read_thread_exits_on_fatal_read_error() {
    let port = Box::new(MockSerialPort::new(
      vec![Ok(4)],
      vec![Err(io::Error::new(
        ErrorKind::BrokenPipe,
        "device unplugged",
      ))],
    ));
    let (tx, _rx) = mpsc::channel(4);
    let token = CancellationToken::new();

    let handle = thread::spawn(move || serial_read_thread(port, tx, token));
    handle
      .join()
      .expect("serial_read_thread should exit cleanly on fatal read error");
  }

  #[test]
  fn serial_read_thread_recovers_from_transient_error_then_exits() {
    let port = Box::new(MockSerialPort::new(
      vec![
        Err(serialport::Error::new(
          serialport::ErrorKind::Io(ErrorKind::TimedOut),
          "timed out",
        )),
        Ok(2),
        Err(serialport::Error::new(
          serialport::ErrorKind::NoDevice,
          "gone",
        )),
      ],
      vec![Ok(vec![0xAA, 0x55])],
    ));
    let (tx, mut rx) = mpsc::channel(4);
    let token = CancellationToken::new();

    let handle = thread::spawn(move || serial_read_thread(port, tx, token));
    handle
      .join()
      .expect("serial_read_thread should exit after NoDevice");
    assert_eq!(rx.try_recv().unwrap(), vec![0xAA, 0x55]);
  }
}
