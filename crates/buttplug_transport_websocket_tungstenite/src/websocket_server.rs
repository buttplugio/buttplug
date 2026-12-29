// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

use buttplug_core::{
  connector::{
    ButtplugConnectorError,
    ButtplugConnectorResultFuture,
    transport::{
      ButtplugConnectorTransport,
      ButtplugConnectorTransportSpecificError,
      ButtplugTransportIncomingMessage,
    },
  },
  message::serializer::ButtplugSerializedMessage,
};
use futures::{FutureExt, SinkExt, StreamExt, future::BoxFuture};
use std::{fmt, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
  net::{TcpListener, TcpStream},
  select,
  sync::{
    Notify,
    mpsc::{Receiver, Sender},
  },
  time::{Instant, MissedTickBehavior, interval_at},
};

#[derive(Clone)]
struct ListenerBoundCallback(Arc<dyn Fn(u16) + Send + Sync>);

impl ListenerBoundCallback {
  fn new(callback: impl Fn(u16) + Send + Sync + 'static) -> Self {
    Self(Arc::new(callback))
  }

  fn call(&self, port: u16) {
    (self.0)(port);
  }
}

impl fmt::Debug for ListenerBoundCallback {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ListenerBoundCallback")
      .finish_non_exhaustive()
  }
}

#[derive(Clone, Debug)]
pub struct ButtplugWebsocketServerTransportBuilder {
  /// TCP/IP address for listening for insecure websocket connections; defaults to localhost:12345
  listen_address: SocketAddr,
  /// Optional callback fired after the listener is bound and the actual local port is known.
  listener_bound_callback: Option<ListenerBoundCallback>,
}

impl Default for ButtplugWebsocketServerTransportBuilder {
  fn default() -> Self {
    Self {
      listen_address: SocketAddr::new(
        std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)),
        12345,
      ),
      listener_bound_callback: None,
    }
  }
}

impl ButtplugWebsocketServerTransportBuilder {
  pub fn listen_address(&mut self, listen_address: SocketAddr) -> &mut Self {
    self.listen_address = listen_address;
    self
  }

  pub fn on_listener_bound(&mut self, callback: impl Fn(u16) + Send + Sync + 'static) -> &mut Self {
    self.listener_bound_callback = Some(ListenerBoundCallback::new(callback));
    self
  }

  pub fn finish(&self) -> ButtplugWebsocketServerTransport {
    ButtplugWebsocketServerTransport {
      listen_address: self.listen_address.clone(),
      listener_bound_callback: self.listener_bound_callback.clone(),
      disconnect_notifier: Arc::new(Notify::new()),
    }
  }
}

use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Message, frame::coding::CloseCode};

async fn send_close_frame<S>(sender: &mut S, code: CloseCode, reason: &'static str)
where
  S: SinkExt<Message> + Unpin,
  S::Error: fmt::Display,
{
  let frame = CloseFrame {
    code,
    reason: reason.into(),
  };
  if let Err(e) = sender.send(Message::Close(Some(frame))).await {
    warn!("Cannot send close frame, assuming connection already closed: {e}");
  }
  if let Err(e) = sender.close().await {
    warn!("Cannot close, assuming connection already closed: {e}");
  }
}

fn format_close_message(frame: Option<CloseFrame>, default: &str) -> String {
  match frame {
    Some(frame) if !frame.reason.is_empty() => {
      format!("{default} ({}: {})", frame.code, frame.reason)
    }
    Some(frame) => format!("{default} ({})", frame.code),
    None => default.to_owned(),
  }
}

const WEBSOCKET_PING_INTERVAL: Duration = Duration::from_millis(10000);

async fn run_connection_loop(
  ws_stream: tokio_tungstenite::WebSocketStream<TcpStream>,
  mut request_receiver: Receiver<ButtplugSerializedMessage>,
  response_sender: Sender<ButtplugTransportIncomingMessage>,
  disconnect_notifier: Arc<Notify>,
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
      _ = disconnect_notifier.notified().fuse() => {
        info!("Websocket server connector requested disconnect.");
        send_close_frame(
          &mut websocket_server_sender,
          CloseCode::Normal,
          "Websocket server connector requested disconnect",
        )
        .await;
        return;
      },
      _ = ping_interval.tick().fuse() => {
        if pong_count == 0 {
          warn!("No pongs received, considering connection closed.");
          let _ = response_sender
            .send(ButtplugTransportIncomingMessage::Close(
              "Websocket ping timeout".to_owned(),
            ))
            .await;
          return;
        }
        pong_count = 0;
        if websocket_server_sender
          .send(tokio_tungstenite::tungstenite::Message::Ping(vec!(0).into()))
          .await
          .is_err() {
          warn!("Cannot send ping to client, considering connection closed.");
          let _ = response_sender
            .send(ButtplugTransportIncomingMessage::Close(
              "Websocket ping failed".to_owned(),
            ))
            .await;
          return;
        }
      },
      serialized_msg = request_receiver.recv().fuse() => {
        if let Some(serialized_msg) = serialized_msg {
          match serialized_msg {
            ButtplugSerializedMessage::Text(text_msg) => {
              trace!("Sending text message: {}", text_msg);
              if websocket_server_sender
                .send(tokio_tungstenite::tungstenite::Message::Text(text_msg.into()))
                .await
                .is_err() {
                warn!("Cannot send text value to server, considering connection closed.");
                return;
              }
            }
            ButtplugSerializedMessage::Binary(binary_msg) => {
              if websocket_server_sender
                .send(tokio_tungstenite::tungstenite::Message::Binary(binary_msg.into()))
                .await
                .is_err() {
                warn!("Cannot send binary value to server, considering connection closed.");
                return;
              }
            }
          }
        } else {
          info!("Websocket server connector owner dropped, disconnecting websocket connection.");
          send_close_frame(
            &mut websocket_server_sender,
            CloseCode::Normal,
            "Websocket server connector owner dropped",
          )
          .await;
          return;
        }
      }
      websocket_server_msg = websocket_server_receiver.next().fuse() => match websocket_server_msg {
        Some(ws_data) => {
          match ws_data {
            Ok(msg) => {
              match msg {
                tokio_tungstenite::tungstenite::Message::Text(text_msg) => {
                  trace!("Got text: {}", text_msg);
                  if response_sender.send(ButtplugTransportIncomingMessage::Message(ButtplugSerializedMessage::Text(text_msg.as_str().to_owned()))).await.is_err() {
                    warn!("Connector that owns transport no longer available, exiting.");
                    break;
                  }
                }
                tokio_tungstenite::tungstenite::Message::Close(frame) => {
                  let close_msg = format_close_message(frame, "Websocket server closed");
                  let _ = response_sender
                    .send(ButtplugTransportIncomingMessage::Close(close_msg))
                    .await;
                  websocket_server_sender
                    .flush()
                    .await
                    .unwrap_or_else(|err| warn!("Cannot flush close frame: {err}"));
                  break;
                }
                tokio_tungstenite::tungstenite::Message::Ping(val) => {
                  if websocket_server_sender
                    .send(tokio_tungstenite::tungstenite::Message::Pong(val))
                    .await
                    .is_err() {
                    warn!("Cannot send pong to client, considering connection closed.");
                    return;
                  }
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
                tokio_tungstenite::tungstenite::Message::Binary(_) => {
                  error!("Don't know how to handle binary message types!");
                }
              }
            },
            Err(err) => {
              warn!("Error from websocket server, assuming disconnection: {:?}", err);
              let _ = response_sender.send(ButtplugTransportIncomingMessage::Close("Websocket server closed".to_owned())).await;
              break;
            }
          }
        },
        None => {
          warn!("Websocket channel closed, breaking");
          return;
        }
      }
    }
  }
}

/// Websocket connector for ButtplugClients, using [tokio_tungstenite]
pub struct ButtplugWebsocketServerTransport {
  listen_address: SocketAddr,
  listener_bound_callback: Option<ListenerBoundCallback>,
  disconnect_notifier: Arc<Notify>,
}

impl ButtplugConnectorTransport for ButtplugWebsocketServerTransport {
  fn connect(
    &self,
    outgoing_receiver: Receiver<ButtplugSerializedMessage>,
    incoming_sender: Sender<ButtplugTransportIncomingMessage>,
  ) -> BoxFuture<'static, Result<(), ButtplugConnectorError>> {
    let disconnect_notifier = self.disconnect_notifier.clone();
    let listener_bound_callback = self.listener_bound_callback.clone();

    let addr = self.listen_address.clone();
    debug!("Websocket: Trying to listen on {}", addr);
    let response_sender_clone = incoming_sender;
    let disconnect_notifier_clone = disconnect_notifier;
    let fut = async move {
      // Create the event loop and TCP listener we'll accept connections on.
      let try_socket = TcpListener::bind(&addr).await;
      debug!("Websocket: Socket bound.");
      let listener = try_socket.map_err(|e| {
        ButtplugConnectorError::TransportSpecificError(
          ButtplugConnectorTransportSpecificError::SocketBindError {
            address: addr,
            kind: e.kind(),
            message: e.to_string(),
          },
        )
      })?;
      debug!("Websocket: Listening on: {}", addr);
      if let Some(callback) = &listener_bound_callback {
        let local_port = listener
          .local_addr()
          .map_err(|e| {
            ButtplugConnectorError::TransportSpecificError(
              ButtplugConnectorTransportSpecificError::GenericNetworkError(format!(
                "Could not determine websocket listener local address: {e}"
              )),
            )
          })?
          .port();
        callback.call(local_port);
      }
      loop {
        let (stream, _) = tokio::select! {
          result = listener.accept() => result.map_err(|e| {
            ButtplugConnectorError::TransportSpecificError(
              ButtplugConnectorTransportSpecificError::GenericNetworkError(format!(
                "Could not accept websocket connection: {e}"
              )),
            )
          })?,
          _ = disconnect_notifier_clone.notified() => {
            return Ok(());
          }
        };
        info!("Websocket: Got connection");
        let ws_stream = match tokio_tungstenite::accept_async(stream).await {
          Ok(ws_stream) => ws_stream,
          Err(err) => {
            error!("Websocket server accept error: {:?}", err);
            continue;
          }
        };
        buttplug_core::spawn!(
          "ButtplugWebsocketServerTransport connection loop",
          async move {
            run_connection_loop(
              ws_stream,
              outgoing_receiver,
              response_sender_clone,
              disconnect_notifier_clone,
              WEBSOCKET_PING_INTERVAL,
            )
            .await;
          }
        );
        return Ok(());
      }
    };

    fut.boxed()
  }

  fn disconnect(self) -> ButtplugConnectorResultFuture {
    let disconnect_notifier = self.disconnect_notifier;
    async move {
      disconnect_notifier.notify_waiters();
      Ok(())
    }
    .boxed()
  }
}

#[cfg(test)]
mod test {
  use super::ButtplugWebsocketServerTransportBuilder;
  use buttplug_core::{
    connector::{
      ButtplugConnectorError,
      transport::{
        ButtplugConnectorTransport,
        ButtplugConnectorTransportSpecificError,
        ButtplugTransportIncomingMessage,
      },
    },
    message::serializer::ButtplugSerializedMessage,
  };
  use std::io::ErrorKind;
  use std::net::SocketAddr;
  use std::sync::{Arc, Mutex};
  use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    sync::mpsc,
  };
  use tokio_tungstenite::connect_async;

  #[tokio::test]
  async fn bind_addr_in_use_returns_structured_error() {
    let _listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = _listener.local_addr().unwrap().port();
    let listen_address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let transport = ButtplugWebsocketServerTransportBuilder::default()
      .listen_address(listen_address)
      .finish();
    let (_outgoing_sender, outgoing_receiver) = mpsc::channel::<ButtplugSerializedMessage>(1);
    let (incoming_sender, _incoming_receiver) =
      mpsc::channel::<ButtplugTransportIncomingMessage>(1);

    let err = transport
      .connect(outgoing_receiver, incoming_sender)
      .await
      .unwrap_err();

    match err {
      ButtplugConnectorError::TransportSpecificError(
        ButtplugConnectorTransportSpecificError::SocketBindError {
          address,
          kind,
          message: _,
        },
      ) => {
        assert_eq!(address, listen_address);
        assert_eq!(kind, ErrorKind::AddrInUse);
      }
      other => panic!("Unexpected error: {other:?}"),
    }
  }

  #[tokio::test]
  async fn listener_bound_callback_receives_actual_port() {
    let bound_port = Arc::new(Mutex::new(None));
    let callback_port = bound_port.clone();
    let transport = ButtplugWebsocketServerTransportBuilder::default()
      .on_listener_bound(move |port| {
        *callback_port.lock().unwrap() = Some(port);
      })
      .finish();
    let (_outgoing_sender, outgoing_receiver) = mpsc::channel::<ButtplugSerializedMessage>(1);
    let (incoming_sender, _incoming_receiver) =
      mpsc::channel::<ButtplugTransportIncomingMessage>(1);
    let connect_task = tokio::spawn(async move {
      let _ = transport.connect(outgoing_receiver, incoming_sender).await;
    });

    tokio::time::timeout(std::time::Duration::from_secs(1), async {
      loop {
        if let Some(port) = *bound_port.lock().unwrap() {
          return port;
        }
        tokio::task::yield_now().await;
      }
    })
    .await
    .expect("listener bound callback was not called");

    let port = bound_port.lock().unwrap().unwrap();
    assert!(port > 0);

    connect_task.abort();
  }

  #[tokio::test]
  async fn malformed_handshake_does_not_stop_listener() {
    let bound_port = Arc::new(Mutex::new(None));
    let callback_port = bound_port.clone();
    let transport = ButtplugWebsocketServerTransportBuilder::default()
      .listen_address("127.0.0.1:0".parse().unwrap())
      .on_listener_bound(move |port| {
        *callback_port.lock().unwrap() = Some(port);
      })
      .finish();
    let (_outgoing_sender, outgoing_receiver) = mpsc::channel::<ButtplugSerializedMessage>(1);
    let (incoming_sender, _incoming_receiver) =
      mpsc::channel::<ButtplugTransportIncomingMessage>(1);
    let connect_task =
      tokio::spawn(async move { transport.connect(outgoing_receiver, incoming_sender).await });

    let port = tokio::time::timeout(std::time::Duration::from_secs(1), async {
      loop {
        if let Some(port) = *bound_port.lock().unwrap() {
          return port;
        }
        tokio::task::yield_now().await;
      }
    })
    .await
    .expect("listener bound callback was not called");

    let mut malformed_client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    malformed_client
      .write_all(b"not a websocket handshake")
      .await
      .unwrap();
    malformed_client.shutdown().await.unwrap();

    let (_websocket, _) = connect_async(format!("ws://127.0.0.1:{port}"))
      .await
      .unwrap();
    assert!(connect_task.await.unwrap().is_ok());
  }

  #[tokio::test]
  async fn server_disconnect_sends_normal_close_frame() {
    use futures::StreamExt;
    use tokio_tungstenite::tungstenite::protocol::{Message, frame::coding::CloseCode};

    let bound_port = Arc::new(Mutex::new(None));
    let callback_port = bound_port.clone();
    let transport = ButtplugWebsocketServerTransportBuilder::default()
      .listen_address("127.0.0.1:0".parse().unwrap())
      .on_listener_bound(move |port| {
        *callback_port.lock().unwrap() = Some(port);
      })
      .finish();
    let (_outgoing_sender, outgoing_receiver) = mpsc::channel::<ButtplugSerializedMessage>(1);
    let (incoming_sender, _incoming_receiver) =
      mpsc::channel::<ButtplugTransportIncomingMessage>(1);
    let connect_fut = transport.connect(outgoing_receiver, incoming_sender);
    let connect_task = tokio::spawn(connect_fut);

    let port = tokio::time::timeout(std::time::Duration::from_secs(1), async {
      loop {
        if let Some(port) = *bound_port.lock().unwrap() {
          return port;
        }
        tokio::task::yield_now().await;
      }
    })
    .await
    .expect("listener bound callback was not called");

    let (mut client_ws, _) = connect_async(format!("ws://127.0.0.1:{port}"))
      .await
      .unwrap();
    connect_task.await.unwrap().unwrap();

    transport.disconnect().await.unwrap();

    let msg = tokio::time::timeout(std::time::Duration::from_secs(2), client_ws.next())
      .await
      .expect("timed out waiting for close frame")
      .expect("stream ended without close frame")
      .expect("websocket error");
    match msg {
      Message::Close(Some(frame)) => {
        assert_eq!(frame.code, CloseCode::Normal);
      }
      other => panic!("Expected Close frame with Normal code, got: {other:?}"),
    }
  }

  #[tokio::test]
  async fn incoming_close_frame_propagates_code_and_reason() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Message, frame::coding::CloseCode};

    let bound_port = Arc::new(Mutex::new(None));
    let callback_port = bound_port.clone();
    let transport = ButtplugWebsocketServerTransportBuilder::default()
      .listen_address("127.0.0.1:0".parse().unwrap())
      .on_listener_bound(move |port| {
        *callback_port.lock().unwrap() = Some(port);
      })
      .finish();
    let (_outgoing_sender, outgoing_receiver) = mpsc::channel::<ButtplugSerializedMessage>(1);
    let (incoming_sender, mut incoming_receiver) =
      mpsc::channel::<ButtplugTransportIncomingMessage>(4);
    let connect_fut = transport.connect(outgoing_receiver, incoming_sender);
    let connect_task = tokio::spawn(connect_fut);

    let port = tokio::time::timeout(std::time::Duration::from_secs(1), async {
      loop {
        if let Some(port) = *bound_port.lock().unwrap() {
          return port;
        }
        tokio::task::yield_now().await;
      }
    })
    .await
    .expect("listener bound callback was not called");

    let (mut client_ws, _) = connect_async(format!("ws://127.0.0.1:{port}"))
      .await
      .unwrap();
    connect_task.await.unwrap().unwrap();

    client_ws
      .send(Message::Close(Some(CloseFrame {
        code: CloseCode::Away,
        reason: "shutting down".into(),
      })))
      .await
      .unwrap();

    let incoming =
      tokio::time::timeout(std::time::Duration::from_secs(2), incoming_receiver.recv())
        .await
        .expect("timed out waiting for close event")
        .expect("incoming channel closed");
    match incoming {
      ButtplugTransportIncomingMessage::Close(msg) => {
        assert!(msg.contains("shutting down"), "unexpected message: {msg}");
      }
      other => panic!("Expected Close message, got: {other:?}"),
    }

    let echoed_close = tokio::time::timeout(std::time::Duration::from_secs(2), client_ws.next())
      .await
      .expect("timed out waiting for echoed close frame")
      .expect("stream ended without echoed close frame")
      .expect("websocket error");
    match echoed_close {
      Message::Close(Some(frame)) => {
        assert_eq!(frame.code, CloseCode::Away);
        assert_eq!(frame.reason, "shutting down");
      }
      other => panic!("Expected echoed Close frame, got: {other:?}"),
    }
  }

  #[tokio::test]
  async fn ping_timeout_fires_under_continuous_outgoing_traffic() {
    use super::run_connection_loop;
    use std::time::Duration;
    use tokio::sync::Notify;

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

    let (outgoing_sender, outgoing_receiver) = mpsc::channel::<ButtplugSerializedMessage>(16);
    let (incoming_sender, mut incoming_receiver) =
      mpsc::channel::<ButtplugTransportIncomingMessage>(4);
    let disconnect_notifier = Arc::new(Notify::new());

    let loop_task = tokio::spawn(run_connection_loop(
      ws_stream,
      outgoing_receiver,
      incoming_sender,
      disconnect_notifier,
      Duration::from_millis(50),
    ));

    // Continuously send outgoing traffic faster than the ping interval.
    let traffic_task = tokio::spawn(async move {
      for _ in 0..30 {
        if outgoing_sender
          .send(ButtplugSerializedMessage::Text("{}".to_owned()))
          .await
          .is_err()
        {
          break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
      }
    });

    let incoming = tokio::time::timeout(Duration::from_secs(2), incoming_receiver.recv())
      .await
      .expect("ping timeout did not fire under continuous outgoing traffic")
      .expect("incoming channel closed without Close message");
    match incoming {
      ButtplugTransportIncomingMessage::Close(msg) => {
        assert!(msg.contains("ping timeout"), "unexpected message: {msg}");
      }
      other => panic!("Expected Close message on ping timeout, got: {other:?}"),
    }

    loop_task.await.unwrap();
    traffic_task.abort();
    client_task.abort();
  }
}
