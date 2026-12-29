// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.
use buttplug_core::{
  connector::{ButtplugConnector, ButtplugConnectorError},
  errors::ButtplugError,
  message::ButtplugServerMessageV4,
  util::stream::convert_broadcast_receiver_to_stream,
};
use buttplug_server::{
  ButtplugServer, ButtplugServerBuilder,
  message::{ButtplugClientMessageVariant, ButtplugServerMessageVariant},
};
use buttplug_server_device_config::UserDeviceIdentifier;
use dashmap::DashSet;
use futures::{FutureExt, Stream, StreamExt, future::Future, pin_mut, select};
use getset::Getters;
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use thiserror::Error;
use tokio::sync::{
  Notify,
  broadcast::{self, Sender},
  mpsc,
};

// Clone derived here to satisfy tokio broadcast requirements.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ButtplugRemoteServerEvent {
  ClientConnecting,
  ClientConnected(String),
  ClientDisconnected,
  DeviceAdded {
    index: u32,
    identifier: UserDeviceIdentifier,
    name: String,
    display_name: Option<String>,
    needs_keepalive: bool,
  },
  DeviceRemoved {
    index: u32,
  },
  OutputObservation {
    device_index: u32,
    feature_index: u32,
    output_type: String,
    value: f64,
  },
  //DeviceCommand(ButtplugDeviceCommandMessageUnion)
}

#[derive(Error, Debug)]
pub enum ButtplugServerConnectorError {
  #[error("Cannot bring up server for connection: {0}")]
  ConnectorError(ButtplugConnectorError),
}

#[derive(Getters)]
pub struct ButtplugRemoteServer {
  #[getset(get = "pub")]
  server: Arc<ButtplugServer>,
  #[getset(get = "pub")]
  event_sender: broadcast::Sender<ButtplugRemoteServerEvent>,
  disconnect_notifier: Arc<Notify>,
  handshake_timeout_ms: u32,
}

async fn run_device_event_stream(
  server: Arc<ButtplugServer>,
  remote_event_sender: broadcast::Sender<ButtplugRemoteServerEvent>,
) {
  let server_receiver = server.server_version_event_stream();
  let known_indexes = DashSet::<u32>::default();

  pin_mut!(server_receiver);
  loop {
    match server_receiver.next().await {
      None => {
        info!("Server disconnected via server disappearance, exiting loop.");
        break;
      }
      Some(msg) => {
        if let ButtplugServerMessageV4::DeviceList(dl) = msg
          && remote_event_sender.receiver_count() > 0
        {
          for da in dl.devices() {
            if known_indexes.contains(&da.1.device_index()) {
              continue;
            }
            if let Some(device_info) = server.device_manager().device_info(da.1.device_index()) {
              let added_event = ButtplugRemoteServerEvent::DeviceAdded {
                index: da.1.device_index(),
                name: da.1.device_name().clone(),
                identifier: device_info.identifier().clone(),
                display_name: device_info.display_name().clone(),
                needs_keepalive: *device_info.needs_keepalive(),
              };
              if remote_event_sender.send(added_event).is_err() {
                error!(
                  "Cannot send event to owner, dropping and assuming local server thread has exited."
                );
              }
              known_indexes.insert(da.1.device_index());
            }
          }
          let indexes = known_indexes.clone();
          let current_indexes: Vec<u32> = dl.devices().keys().cloned().collect();
          for dr in indexes {
            if current_indexes.contains(&dr) {
              continue;
            }
            let removed_event = ButtplugRemoteServerEvent::DeviceRemoved { index: dr };
            if remote_event_sender.send(removed_event).is_err() {
              error!(
                "Cannot send event to owner, dropping and assuming local server thread has exited."
              );
            }
            known_indexes.remove(&dr);
          }
        }
      }
    }
  }
}

async fn run_server<ConnectorType>(
  server: Arc<ButtplugServer>,
  remote_event_sender: broadcast::Sender<ButtplugRemoteServerEvent>,
  connector: ConnectorType,
  mut connector_receiver: mpsc::Receiver<ButtplugClientMessageVariant>,
  disconnect_notifier: Arc<Notify>,
  handshake_timeout_ms: u32,
) where
  ConnectorType:
    ButtplugConnector<ButtplugServerMessageVariant, ButtplugClientMessageVariant> + 'static,
{
  info!("Starting remote server loop");
  if remote_event_sender.receiver_count() > 0
    && remote_event_sender
      .send(ButtplugRemoteServerEvent::ClientConnecting)
      .is_err()
  {
    warn!("Cannot update remote about client connecting");
  }
  let shared_connector = Arc::new(connector);
  let server_receiver = server.server_version_event_stream();
  let client_version_receiver = server.event_stream();
  let handshake_timer = async move {
    if handshake_timeout_ms > 0 {
      tokio::time::sleep(Duration::from_millis(handshake_timeout_ms.into())).await;
    } else {
      std::future::pending::<()>().await;
    }
  }
  .fuse();
  pin_mut!(server_receiver);
  pin_mut!(client_version_receiver);
  pin_mut!(handshake_timer);
  loop {
    select! {
      _ = handshake_timer => {
        if !server.connected() {
          warn!(
            "Client did not complete RequestServerInfo handshake within {}ms, disconnecting.",
            handshake_timeout_ms
          );
          if let Err(err) = shared_connector.disconnect().await {
            warn!("Error disconnecting connector after handshake timeout: {:?}", err);
          }
          if remote_event_sender.receiver_count() > 0
            && remote_event_sender
              .send(ButtplugRemoteServerEvent::ClientDisconnected)
              .is_err()
          {
            warn!("Cannot update remote about client disconnection");
          }
          break;
        }
      },
      connector_msg = connector_receiver.recv().fuse() => match connector_msg {
        None => {
          info!("Connector disconnected, exiting loop.");
          if remote_event_sender.receiver_count() > 0 && remote_event_sender.send(ButtplugRemoteServerEvent::ClientDisconnected).is_err() {
            warn!("Cannot update remote about client disconnection");
          }
          break;
        }
        Some(client_message) => {
          trace!("Got message from connector: {:?}", client_message);
          let server_clone = server.clone();
          let connected = server_clone.connected();
          let connector_clone = shared_connector.clone();
          let remote_event_sender_clone = remote_event_sender.clone();
          buttplug_core::spawn!("ButtplugRemoteServer loop", async move {
            match server_clone.parse_message(client_message.clone()).await {
              Ok(ret_msg) => {
                // Only send event if we just connected. Sucks to check it on every message but the boolean check should be quick.
                if !connected
                  && server_clone.connected()
                  && remote_event_sender_clone.receiver_count() > 0
                  && remote_event_sender_clone
                    .send(ButtplugRemoteServerEvent::ClientConnected(
                      server_clone
                        .client_name()
                        .unwrap_or("Buttplug Client (No name specified)".to_owned())
                        .clone(),
                    ))
                    .is_err()
                {
                  error!("Cannot send event to owner, dropping and assuming local server thread has exited.");
                }
                if connector_clone.send(ret_msg).await.is_err() {
                  error!("Cannot send reply to server, dropping and assuming remote server thread has exited.");
                }
              },
              Err(err_msg) => {
                if connector_clone.send(err_msg).await.is_err() {
                  error!("Cannot send reply to server, dropping and assuming remote server thread has exited.");
                }
              }
            }
          });
        }
      },
      _ = disconnect_notifier.notified().fuse() => {
        info!("Server disconnected via controller disappearance, exiting loop.");
        break;
      },
      server_msg = server_receiver.next().fuse() => match server_msg {
        None => {
          info!("Server disconnected via server disappearance, exiting loop.");
          break;
        }
        Some(_) => {
          /*
          if remote_event_sender.receiver_count() > 0 {
            match &msg {
              ButtplugServerMessageV4::DeviceAdded(da) => {
                if let Some(device_info) = server.device_manager().device_info(da.device_index()) {
                  let added_event = ButtplugRemoteServerEvent::DeviceAdded { index: da.device_index(), name: da.device_name().clone(), identifier: device_info.identifier().clone().into(), display_name: device_info.display_name().clone() };
                  if remote_event_sender.send(added_event).is_err() {
                    error!("Cannot send event to owner, dropping and assuming local server thread has exited.");
                  }
                }
              },
              ButtplugServerMessageV4::DeviceRemoved(dr) => {
                let removed_event = ButtplugRemoteServerEvent::DeviceRemoved { index: dr.device_index() };
                if remote_event_sender.send(removed_event).is_err() {
                  error!("Cannot send event to owner, dropping and assuming local server thread has exited.");
                }
              },
              _ => {}
            }
          }
          */
        }
      },
      client_msg = client_version_receiver.next().fuse() => match client_msg {
        None => {
          info!("Server disconnected via server disappearance, exiting loop.");
          break;
        }
        Some(msg) => {
          let connector_clone = shared_connector.clone();
          if connector_clone.send(msg).await.is_err() {
            error!("Server disappeared, exiting remote server thread.");
          }
        }
      }
    };
  }
  if let Err(err) = server.disconnect().await {
    error!("Error disconnecting server: {:?}", err);
  }
  info!("Exiting remote server loop");
}

impl Default for ButtplugRemoteServer {
  fn default() -> Self {
    Self::new(
      ButtplugServerBuilder::default()
        .finish()
        .expect("Default is infallible"),
      &None,
    )
  }
}

impl ButtplugRemoteServer {
  pub fn new(
    server: ButtplugServer,
    event_sender: &Option<Sender<ButtplugRemoteServerEvent>>,
  ) -> Self {
    let event_sender = if let Some(sender) = event_sender {
      sender.clone()
    } else {
      broadcast::channel(256).0
    };
    // Thanks to the existence of the backdoor server, device updates can happen for the lifetime to
    // the RemoteServer instance, not just during client connect. We need to make sure these are
    // emitted to the frontend.
    let server = Arc::new(server);
    {
      let server = server.clone();
      tokio::spawn({
        let server = server;
        let event_sender = event_sender.clone();
        async move {
          run_device_event_stream(server, event_sender).await;
        }
      });
    }
    {
      let server = server.clone();
      let event_sender = event_sender.clone();
      tokio::spawn(async move {
        if let Some(obs_stream) = server.output_observation_stream() {
          futures::pin_mut!(obs_stream);
          while let Some(obs) = futures::StreamExt::next(&mut obs_stream).await {
            if event_sender.receiver_count() > 0 {
              let _ = event_sender.send(ButtplugRemoteServerEvent::OutputObservation {
                device_index: obs.device_index,
                feature_index: obs.feature_index,
                output_type: obs.output_type,
                value: obs.value,
              });
            }
          }
          trace!("Output observation stream ended");
        }
      });
    }
    Self {
      event_sender,
      server,
      disconnect_notifier: Arc::new(Notify::new()),
      handshake_timeout_ms: 0,
    }
  }

  pub fn with_handshake_timeout_ms(mut self, handshake_timeout_ms: u32) -> Self {
    self.handshake_timeout_ms = handshake_timeout_ms;
    self
  }

  pub fn event_stream(&self) -> impl Stream<Item = ButtplugRemoteServerEvent> + use<> {
    convert_broadcast_receiver_to_stream(self.event_sender.subscribe())
  }

  pub fn start<ConnectorType>(
    &self,
    mut connector: ConnectorType,
  ) -> impl Future<Output = Result<(), ButtplugServerConnectorError>> + use<ConnectorType>
  where
    ConnectorType:
      ButtplugConnector<ButtplugServerMessageVariant, ButtplugClientMessageVariant> + 'static,
  {
    let server = self.server.clone();
    let event_sender = self.event_sender.clone();
    let disconnect_notifier = self.disconnect_notifier.clone();
    let handshake_timeout_ms = self.handshake_timeout_ms;
    async move {
      let (connector_sender, connector_receiver) = mpsc::channel(256);
      // Due to the connect method requiring a mutable connector, we must connect before starting up
      // our server loop. Anything that needs to happen outside of the client connection session
      // should happen around this. This flow is locked.
      connector
        .connect(connector_sender)
        .await
        .map_err(ButtplugServerConnectorError::ConnectorError)?;
      run_server(
        server,
        event_sender,
        connector,
        connector_receiver,
        disconnect_notifier,
        handshake_timeout_ms,
      )
      .await;
      Ok(())
    }
  }

  pub async fn disconnect(&self) -> Result<(), ButtplugError> {
    self.disconnect_notifier.notify_waiters();
    Ok(())
  }

  pub async fn shutdown(&self) -> Result<(), ButtplugError> {
    self.server.shutdown().await?;
    Ok(())
  }
}

impl Drop for ButtplugRemoteServer {
  fn drop(&mut self) {
    self.disconnect_notifier.notify_waiters();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use buttplug_core::{
    connector::ButtplugConnectorResultFuture,
    message::{ButtplugClientMessageV4, ButtplugMessageSpecVersion, RequestServerInfoV4},
  };
  use futures::future;
  use std::sync::atomic::{AtomicBool, Ordering};

  struct MockServerConnector {
    incoming_tx_holder: Arc<tokio::sync::Mutex<Option<mpsc::Sender<ButtplugClientMessageVariant>>>>,
    disconnected: Arc<AtomicBool>,
  }

  impl MockServerConnector {
    fn new() -> (
      Self,
      Arc<tokio::sync::Mutex<Option<mpsc::Sender<ButtplugClientMessageVariant>>>>,
      Arc<AtomicBool>,
    ) {
      let incoming_tx_holder = Arc::new(tokio::sync::Mutex::new(None));
      let disconnected = Arc::new(AtomicBool::new(false));
      (
        Self {
          incoming_tx_holder: incoming_tx_holder.clone(),
          disconnected: disconnected.clone(),
        },
        incoming_tx_holder,
        disconnected,
      )
    }
  }

  impl ButtplugConnector<ButtplugServerMessageVariant, ButtplugClientMessageVariant>
    for MockServerConnector
  {
    fn connect(
      &mut self,
      message_sender: mpsc::Sender<ButtplugClientMessageVariant>,
    ) -> ButtplugConnectorResultFuture {
      let holder = self.incoming_tx_holder.clone();
      async move {
        *holder.lock().await = Some(message_sender);
        Ok(())
      }
      .boxed()
    }

    fn disconnect(&self) -> ButtplugConnectorResultFuture {
      self.disconnected.store(true, Ordering::SeqCst);
      let holder = self.incoming_tx_holder.clone();
      async move {
        *holder.lock().await = None;
        Ok(())
      }
      .boxed()
    }

    fn send(&self, _msg: ButtplugServerMessageVariant) -> ButtplugConnectorResultFuture {
      future::ready(Ok(())).boxed()
    }
  }

  #[tokio::test]
  async fn emits_client_connecting_and_disconnects_on_handshake_timeout() {
    let remote_server = ButtplugRemoteServer::default().with_handshake_timeout_ms(50);
    let mut events = Box::pin(remote_server.event_stream());
    let (connector, _incoming_tx, disconnected) = MockServerConnector::new();

    let run_task = tokio::spawn(remote_server.start(connector));

    let first = tokio::time::timeout(Duration::from_secs(1), events.next())
      .await
      .expect("timed out waiting for ClientConnecting")
      .expect("event stream ended");
    assert!(matches!(first, ButtplugRemoteServerEvent::ClientConnecting));

    let second = tokio::time::timeout(Duration::from_secs(1), events.next())
      .await
      .expect("timed out waiting for ClientDisconnected")
      .expect("event stream ended");
    assert!(matches!(
      second,
      ButtplugRemoteServerEvent::ClientDisconnected
    ));
    assert!(disconnected.load(Ordering::SeqCst));
    run_task.await.unwrap().unwrap();
  }

  #[tokio::test]
  async fn completes_handshake_before_timeout_without_disconnecting() {
    let remote_server = Arc::new(ButtplugRemoteServer::default().with_handshake_timeout_ms(100));
    let mut events = Box::pin(remote_server.event_stream());
    let (connector, incoming_tx, disconnected) = MockServerConnector::new();

    let server_clone = remote_server.clone();
    let run_task = tokio::spawn(async move { server_clone.start(connector).await });

    let first = tokio::time::timeout(Duration::from_secs(1), events.next())
      .await
      .expect("timed out waiting for ClientConnecting")
      .expect("event stream ended");
    assert!(matches!(first, ButtplugRemoteServerEvent::ClientConnecting));

    let tx = incoming_tx
      .lock()
      .await
      .clone()
      .expect("connector connected");
    tx.send(ButtplugClientMessageVariant::V4(
      ButtplugClientMessageV4::RequestServerInfo(RequestServerInfoV4::new(
        "Test Client",
        ButtplugMessageSpecVersion::Version4,
        0,
      )),
    ))
    .await
    .unwrap();

    let second = tokio::time::timeout(Duration::from_secs(1), events.next())
      .await
      .expect("timed out waiting for ClientConnected")
      .expect("event stream ended");
    assert!(matches!(
      second,
      ButtplugRemoteServerEvent::ClientConnected(ref name) if name == "Test Client"
    ));

    // Wait past the 100ms handshake timeout to confirm the server stays connected.
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(!disconnected.load(Ordering::SeqCst));

    remote_server.disconnect().await.unwrap();
    run_task.await.unwrap().unwrap();
  }
}
