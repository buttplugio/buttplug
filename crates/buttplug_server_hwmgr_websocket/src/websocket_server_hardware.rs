// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use super::websocket_server_comm_manager::WebsocketServerDeviceCommManagerInitInfo;
use async_trait::async_trait;
use buttplug_core::errors::ButtplugDeviceError;
use buttplug_server::device::hardware::{
  GenericHardwareSpecializer,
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
};
use buttplug_server_device_config::{Endpoint, ProtocolCommunicationSpecifier, WebsocketSpecifier};
use futures::{
  FutureExt,
  SinkExt,
  StreamExt,
  future::{self, BoxFuture},
};
use std::{
  fmt::{self, Debug},
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  },
  time::Duration,
};
use tokio::{
  net::TcpStream,
  select,
  sync::{
    Mutex,
    broadcast::{self, error::RecvError},
    mpsc::{Receiver, Sender, channel},
  },
  time::{Instant, MissedTickBehavior, interval_at},
};
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Message, frame::coding::CloseCode};
use tokio_util::sync::CancellationToken;

const WEBSOCKET_PING_INTERVAL: Duration = Duration::from_millis(10000);

async fn run_connection_loop(
  address: &str,
  event_sender: broadcast::Sender<HardwareEvent>,
  ws_stream: tokio_tungstenite::WebSocketStream<TcpStream>,
  mut request_receiver: Receiver<Vec<u8>>,
  response_sender: broadcast::Sender<Vec<u8>>,
  ping_interval_duration: Duration,
) {
  info!("Starting websocket server connection event loop.");

  let (mut websocket_server_sender, mut websocket_server_receiver) = ws_stream.split();

  // Start pong count at 1, so we'll clear it after sending our first ping.
  let mut pong_count = 1u32;
  let mut ping_interval = interval_at(
    Instant::now() + ping_interval_duration,
    ping_interval_duration,
  );
  ping_interval.set_missed_tick_behavior(MissedTickBehavior::Delay);

  loop {
    select! {
      _ = ping_interval.tick() => {
        if pong_count == 0 {
          error!("No pongs received, considering connection closed.");
          break;
        }
        pong_count = 0;
        if websocket_server_sender
          .send(tokio_tungstenite::tungstenite::Message::Ping(vec!(0).into()))
          .await
          .is_err() {
          error!("Cannot send ping to client, considering connection closed.");
          break;
        }
      }
      ws_msg = request_receiver.recv() => {
        if let Some(binary_msg) = ws_msg {
          if websocket_server_sender
            .send(tokio_tungstenite::tungstenite::Message::Binary(binary_msg.into()))
            .await
            .is_err() {
            error!("Cannot send binary value to client, considering connection closed.");
            break;
          }
        } else {
          info!("Websocket server connector owner dropped, disconnecting websocket connection.");
          break;
        }
      }
      websocket_server_msg = websocket_server_receiver.next() => match websocket_server_msg {
        Some(ws_data) => {
          match ws_data {
            Ok(msg) => {
              match msg {
                tokio_tungstenite::tungstenite::Message::Text(text_msg) => {
                  // If someone accidentally packs text, politely turn it into binary for them.
                  let _ = response_sender.send(text_msg.as_bytes().to_vec());
                }
                tokio_tungstenite::tungstenite::Message::Binary(binary_msg) => {
                  // If no one is listening, ignore output.
                  let _ = response_sender.send(binary_msg.to_vec());
                }
                tokio_tungstenite::tungstenite::Message::Close(_) => {
                  // Drop the error if no one receives the message, we're breaking anyways.
                  let _ = event_sender
                    .send(HardwareEvent::Disconnected(
                      address.to_owned()
                    ));
                  if let Err(e) = websocket_server_sender.flush().await {
                    error!("Error acknowledging websocket close: {}", e);
                  }
                  return;
                }
                tokio_tungstenite::tungstenite::Message::Ping(_) => {
                  // noop
                  continue;
                }
                tokio_tungstenite::tungstenite::Message::Frame(_) => {
                  // noop
                  continue;
                }
                tokio_tungstenite::tungstenite::Message::Pong(_) => {
                  pong_count += 1;
                  continue;
                }
              }
            },
            Err(err) => {
              error!("Error from websocket server, assuming disconnection: {:?}", err);
              break;
            }
          }
        },
        None => {
          error!("Websocket channel closed, breaking");
          break;
        }
      }
    }
  }

  let _ = event_sender.send(HardwareEvent::Disconnected(address.to_owned()));
  let _ = websocket_server_sender
    .send(Message::Close(Some(CloseFrame {
      code: CloseCode::Normal,
      reason: "Websocket device connection closed".into(),
    })))
    .await;
  if let Err(e) = websocket_server_sender.close().await {
    error!("Error closing websocket: {}", e);
  }
  debug!("Exiting Websocket Server Device control loop.");
}

impl Debug for WebsocketServerHardwareConnector {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("WebsocketServerHardwareConnector")
      .field("info", &self.info)
      .finish()
  }
}

pub struct WebsocketServerHardwareConnector {
  info: WebsocketServerDeviceCommManagerInitInfo,
  outgoing_sender: Sender<Vec<u8>>,
  incoming_broadcaster: broadcast::Sender<Vec<u8>>,
  device_event_sender: broadcast::Sender<HardwareEvent>,
}

impl WebsocketServerHardwareConnector {
  pub fn new(
    info: WebsocketServerDeviceCommManagerInitInfo,
    ws_stream: tokio_tungstenite::WebSocketStream<TcpStream>,
  ) -> Self {
    let (outgoing_sender, outgoing_receiver) = channel(256);
    let (incoming_broadcaster, _) = broadcast::channel(256);
    let incoming_broadcaster_clone = incoming_broadcaster.clone();
    let (device_event_sender, _) = broadcast::channel(256);
    let device_event_sender_clone = device_event_sender.clone();
    let address = info.address().clone();
    buttplug_core::spawn!(async move {
      run_connection_loop(
        &address,
        device_event_sender_clone,
        ws_stream,
        outgoing_receiver,
        incoming_broadcaster_clone,
        WEBSOCKET_PING_INTERVAL,
      )
      .await;
    });
    Self {
      info,
      outgoing_sender,
      incoming_broadcaster,
      device_event_sender,
    }
  }
}

#[async_trait]
impl HardwareConnector for WebsocketServerHardwareConnector {
  fn specifier(&self) -> ProtocolCommunicationSpecifier {
    ProtocolCommunicationSpecifier::Websocket(WebsocketSpecifier::new(self.info.identifier()))
  }

  async fn connect(&mut self) -> Result<Box<dyn HardwareSpecializer>, ButtplugDeviceError> {
    let hardware_internal = WebsocketServerHardware::new(
      self.device_event_sender.clone(),
      self.info.clone(),
      self.outgoing_sender.clone(),
      self.incoming_broadcaster.clone(),
    );
    let hardware = Hardware::new(
      self.info.identifier(),
      self.info.address(),
      &[Endpoint::Rx, Endpoint::Tx],
      &None,
      false,
      Box::new(hardware_internal),
    );
    Ok(Box::new(GenericHardwareSpecializer::new(hardware)))
  }
}

pub struct WebsocketServerHardware {
  connected: Arc<AtomicBool>,
  subscribed: Arc<AtomicBool>,
  subscribe_token: Arc<Mutex<Option<CancellationToken>>>,
  info: WebsocketServerDeviceCommManagerInitInfo,
  outgoing_sender: Sender<Vec<u8>>,
  incoming_broadcaster: broadcast::Sender<Vec<u8>>,
  device_event_sender: broadcast::Sender<HardwareEvent>,
}

impl WebsocketServerHardware {
  pub fn new(
    device_event_sender: broadcast::Sender<HardwareEvent>,
    info: WebsocketServerDeviceCommManagerInitInfo,
    outgoing_sender: Sender<Vec<u8>>,
    incoming_broadcaster: broadcast::Sender<Vec<u8>>,
  ) -> Self {
    Self {
      connected: Arc::new(AtomicBool::new(true)),
      info,
      outgoing_sender,
      incoming_broadcaster,
      device_event_sender,
      subscribed: Arc::new(AtomicBool::new(false)),
      subscribe_token: Arc::new(Mutex::new(None)),
    }
  }
}

impl HardwareInternal for WebsocketServerHardware {
  fn event_stream(&self) -> broadcast::Receiver<HardwareEvent> {
    self.device_event_sender.subscribe()
  }

  fn disconnect(&self) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    let connected = self.connected.clone();
    async move {
      connected.store(false, Ordering::Relaxed);
      Ok(())
    }
    .boxed()
  }

  fn read_value(
    &self,
    _msg: &HardwareReadCmd,
  ) -> BoxFuture<'static, Result<HardwareReading, ButtplugDeviceError>> {
    future::ready(Err(ButtplugDeviceError::UnhandledCommand(
      "Websocket Hardware does not support read".to_owned(),
    )))
    .boxed()
  }

  fn write_value(
    &self,
    msg: &HardwareWriteCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    let sender = self.outgoing_sender.clone();
    let data = msg.data().clone();
    // TODO Should check endpoint validity
    async move {
      sender.send(data).await.map_err(|err| {
        ButtplugDeviceError::DeviceCommunicationError(format!(
          "Could not write value to websocket device: {err}"
        ))
      })
    }
    .boxed()
  }

  fn subscribe(
    &self,
    _msg: &HardwareSubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    if self.subscribed.load(Ordering::Relaxed) {
      error!("Endpoint already subscribed somehow!");
      return future::ready(Ok(())).boxed();
    }
    // TODO Should check endpoint validity
    let mut data_receiver = self.incoming_broadcaster.subscribe();
    let event_sender = self.device_event_sender.clone();
    let address = self.info.address().clone();
    let subscribed = self.subscribed.clone();
    let subscribed_token = self.subscribe_token.clone();
    async move {
      subscribed.store(true, Ordering::Relaxed);
      let token = CancellationToken::new();
      let child_token = token.child_token();
      *(subscribed_token.lock().await) = Some(token);
      buttplug_core::spawn!("WebsocketServerHardware subscription", async move {
        loop {
          select! {
            result = data_receiver.recv().fuse() => {
              match result {
                Ok(data) => {
                  debug!("Got websocket data! {:?}", data);
                  // We don't really care if there's no one to send the error to here.
                  let _ = event_sender
                    .send(HardwareEvent::Notification(
                      address.clone(),
                      Endpoint::Tx,
                      data,
                    ));
                },
                Err(RecvError::Lagged(skipped)) => {
                  warn!(
                    "Websocket server hardware subscription lagged, skipped {} messages",
                    skipped
                  );
                  continue;
                }
                Err(RecvError::Closed) => break,
              }
            },
            _ = child_token.cancelled().fuse() => {
              break;
            }
          }
        }
        info!("Data channel closed, ending websocket server device listener task");
      });
      Ok(())
    }
    .boxed()
  }

  fn unsubscribe(
    &self,
    _msg: &HardwareUnsubscribeCmd,
  ) -> BoxFuture<'static, Result<(), ButtplugDeviceError>> {
    if self.subscribed.load(Ordering::Relaxed) {
      let subscribed = self.subscribed.clone();
      let subscribed_token = self.subscribe_token.clone();
      async move {
        subscribed.store(false, Ordering::Relaxed);
        let token = (subscribed_token.lock().await)
          .take()
          .expect("If we were subscribed, we'll have a token.");
        token.cancel();
        Ok(())
      }
      .boxed()
    } else {
      future::ready(Err(ButtplugDeviceError::DeviceCommunicationError(
        "Device not subscribed.".to_owned(),
      )))
      .boxed()
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{WebsocketServerHardware, run_connection_loop};
  use crate::websocket_server_comm_manager::WebsocketServerDeviceCommManagerInitInfo;
  use buttplug_server::device::hardware::{
    HardwareEvent,
    HardwareInternal,
    HardwareSubscribeCmd,
    HardwareUnsubscribeCmd,
  };
  use buttplug_server_device_config::Endpoint;
  use std::time::Duration;
  use tokio::{
    net::TcpListener,
    sync::{broadcast, mpsc},
  };
  use tokio_tungstenite::connect_async;
  use uuid::Uuid;

  fn test_init_info() -> WebsocketServerDeviceCommManagerInitInfo {
    serde_json::from_str(r#"{"identifier":"ws-test","address":"ws-test-addr","version":1}"#)
      .expect("test init info JSON should deserialize")
  }

  #[tokio::test]
  async fn subscription_survives_lag_and_exits_on_unsubscribe() {
    let (outgoing_sender, _outgoing_receiver) = mpsc::channel::<Vec<u8>>(16);
    let (incoming_broadcaster, _) = broadcast::channel::<Vec<u8>>(256);
    let (device_event_sender, _) = broadcast::channel::<HardwareEvent>(512);
    let hardware = WebsocketServerHardware::new(
      device_event_sender,
      test_init_info(),
      outgoing_sender,
      incoming_broadcaster.clone(),
    );
    let mut event_receiver = hardware.event_stream();

    // subscribe() creates the broadcast::Receiver before the returned future spawns the listener
    // task, so sending >256 messages before awaiting deterministically forces RecvError::Lagged.
    let subscribe_fut =
      hardware.subscribe(&HardwareSubscribeCmd::new(Uuid::new_v4(), Endpoint::Rx));
    for _ in 0..300 {
      let _ = incoming_broadcaster.send(vec![0xAA]);
    }
    subscribe_fut.await.expect("subscribe should succeed");

    let first = tokio::time::timeout(Duration::from_secs(2), event_receiver.recv())
      .await
      .expect("timed out waiting for notification after lag")
      .expect("event channel should stay open");
    match first {
      HardwareEvent::Notification(addr, endpoint, data) => {
        assert_eq!(addr, "ws-test-addr");
        assert_eq!(endpoint, Endpoint::Tx);
        assert_eq!(data, vec![0xAA]);
      }
      other => panic!("Expected HardwareEvent::Notification, got: {other:?}"),
    }

    let sentinel = vec![0xDE, 0xAD, 0xBE, 0xEF];
    incoming_broadcaster
      .send(sentinel.clone())
      .expect("subscription task should still be receiving after lag");

    tokio::time::timeout(Duration::from_secs(2), async {
      loop {
        match event_receiver.recv().await.expect("event channel closed") {
          HardwareEvent::Notification(addr, endpoint, data)
            if addr == "ws-test-addr" && endpoint == Endpoint::Tx && data == sentinel =>
          {
            break;
          }
          HardwareEvent::Notification(_, _, _) => continue,
          other => panic!("Unexpected hardware event: {other:?}"),
        }
      }
    })
    .await
    .expect("subsequent message after lag was not forwarded");

    hardware
      .unsubscribe(&HardwareUnsubscribeCmd::new(Uuid::new_v4(), Endpoint::Rx))
      .await
      .expect("unsubscribe should succeed");

    tokio::time::timeout(Duration::from_secs(2), async {
      while incoming_broadcaster.receiver_count() > 0 {
        tokio::task::yield_now().await;
      }
    })
    .await
    .expect("subscription task did not exit after unsubscribe");
  }

  #[tokio::test]
  async fn subscription_exits_when_incoming_channel_closes() {
    let (outgoing_sender, _outgoing_receiver) = mpsc::channel::<Vec<u8>>(16);
    let (incoming_broadcaster, _) = broadcast::channel::<Vec<u8>>(256);
    let (device_event_sender, _) = broadcast::channel::<HardwareEvent>(16);
    let hardware = WebsocketServerHardware::new(
      device_event_sender,
      test_init_info(),
      outgoing_sender,
      incoming_broadcaster.clone(),
    );
    let mut event_receiver = hardware.event_stream();

    hardware
      .subscribe(&HardwareSubscribeCmd::new(Uuid::new_v4(), Endpoint::Rx))
      .await
      .expect("subscribe should succeed");

    // Dropping both incoming_broadcaster and hardware drops all senders for incoming_broadcaster
    // as well as every clone of device_event_sender except the one held by the subscription task.
    drop(incoming_broadcaster);
    drop(hardware);

    let result = tokio::time::timeout(Duration::from_secs(2), event_receiver.recv())
      .await
      .expect("subscription task did not exit when incoming channel closed");
    assert!(
      matches!(result, Err(broadcast::error::RecvError::Closed)),
      "expected event stream to close once subscription task exited, got: {result:?}"
    );
  }

  #[tokio::test]
  async fn ping_timeout_emits_disconnected_under_continuous_outgoing_traffic() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let client_task = tokio::spawn(async move {
      let (_ws, _) = connect_async(format!("ws://127.0.0.1:{port}"))
        .await
        .unwrap();
      // Hold the socket open without reading or responding to pings.
      tokio::time::sleep(Duration::from_secs(5)).await;
    });

    let (stream, _) = listener.accept().await.unwrap();
    let ws_stream = tokio_tungstenite::accept_async(stream).await.unwrap();

    let (outgoing_sender, outgoing_receiver) = mpsc::channel::<Vec<u8>>(16);
    let (response_sender, _response_receiver) = broadcast::channel::<Vec<u8>>(16);
    let (event_sender, mut event_receiver) = broadcast::channel::<HardwareEvent>(4);

    let loop_task = tokio::spawn(async move {
      run_connection_loop(
        "ws-test-device",
        event_sender,
        ws_stream,
        outgoing_receiver,
        response_sender,
        Duration::from_millis(50),
      )
      .await;
    });

    let traffic_task = tokio::spawn(async move {
      for _ in 0..30 {
        if outgoing_sender.send(vec![0x01, 0x02]).await.is_err() {
          break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
      }
    });

    let event = tokio::time::timeout(Duration::from_secs(2), event_receiver.recv())
      .await
      .expect("ping timeout did not emit HardwareEvent::Disconnected")
      .expect("event channel closed");
    match event {
      HardwareEvent::Disconnected(addr) => assert_eq!(addr, "ws-test-device"),
      other => panic!("Expected HardwareEvent::Disconnected, got: {other:?}"),
    }

    loop_task.await.unwrap();
    traffic_task.abort();
    client_task.abort();
  }
}
