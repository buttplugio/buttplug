// Buttplug Rust Source Code File - See https://buttplug.io for more info.
//
// Copyright 2016-2026 Nonpolynomial Labs LLC. All rights reserved.
//
// Licensed under the BSD 3-Clause license. See LICENSE file in the project root
// for full license information.

//! Handling of websockets using async-tungstenite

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
use rustls::{
  ClientConfig,
  SignatureScheme,
  client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
};
use std::sync::Arc;
use tokio::{
  select,
  sync::{
    Notify,
    mpsc::{Receiver, Sender},
  },
};
use tokio_tungstenite::{
  Connector,
  connect_async,
  connect_async_tls_with_config,
  tungstenite::protocol::{CloseFrame, Message, frame::coding::CloseCode},
};
use url::Url;

pub fn get_rustls_config_dangerous() -> ClientConfig {
  let store = rustls::RootCertStore::empty();

  // As of rustls v0.22, safe defaults are provided by default in the ClientConfig builder.
  let mut config = ClientConfig::builder()
    .with_root_certificates(store)
    .with_no_client_auth();
  config
    .dangerous()
    .set_certificate_verifier(Arc::new(NoCertificateVerification {}));

  config
}
#[derive(Debug)]
pub struct NoCertificateVerification {}
impl ServerCertVerifier for NoCertificateVerification {
  fn verify_server_cert(
    &self,
    _end_entity: &rustls::pki_types::CertificateDer,
    _intermediates: &[rustls::pki_types::CertificateDer],
    _server_name: &rustls::pki_types::ServerName,
    _ocsp: &[u8],
    _now: rustls::pki_types::UnixTime,
  ) -> Result<ServerCertVerified, rustls::Error> {
    Ok(ServerCertVerified::assertion())
  }

  fn verify_tls12_signature(
    &self,
    _message: &[u8],
    _cert: &rustls::pki_types::CertificateDer<'_>,
    _dss: &rustls::DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, rustls::Error> {
    Ok(HandshakeSignatureValid::assertion())
  }

  fn verify_tls13_signature(
    &self,
    _message: &[u8],
    _cert: &rustls::pki_types::CertificateDer<'_>,
    _dss: &rustls::DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, rustls::Error> {
    Ok(HandshakeSignatureValid::assertion())
  }

  fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
    vec![
      SignatureScheme::ECDSA_NISTP256_SHA256,
      SignatureScheme::ECDSA_NISTP384_SHA384,
      SignatureScheme::ECDSA_NISTP521_SHA512,
      SignatureScheme::ECDSA_SHA1_Legacy,
      SignatureScheme::ED25519,
      SignatureScheme::ED448,
      SignatureScheme::RSA_PKCS1_SHA1,
      SignatureScheme::RSA_PKCS1_SHA1,
      SignatureScheme::RSA_PKCS1_SHA256,
      SignatureScheme::RSA_PKCS1_SHA384,
      SignatureScheme::RSA_PKCS1_SHA512,
      SignatureScheme::RSA_PSS_SHA256,
      SignatureScheme::RSA_PSS_SHA384,
      SignatureScheme::RSA_PSS_SHA512,
    ]
  }
}

/// Websocket connector for ButtplugClients, using [tokio_tungstenite]
pub struct ButtplugWebsocketClientTransport {
  /// Address of the server we'll connect to.
  address: String,
  /// If true, use a TLS wrapper on our connection.
  should_use_tls: bool,
  /// If true, bypass certificate verification. Should be true for self-signed
  /// certs.
  bypass_cert_verify: bool,
  /// Internally held sender, used for when disconnect is called.
  disconnect_notifier: Arc<Notify>,
}

impl ButtplugWebsocketClientTransport {
  fn create(address: &str, should_use_tls: bool, bypass_cert_verify: bool) -> Self {
    Self {
      should_use_tls,
      address: address.to_owned(),
      bypass_cert_verify,
      disconnect_notifier: Arc::new(Notify::new()),
    }
  }

  /// Creates a new connector for "ws://" addresses
  ///
  /// Returns a websocket connector for connecting over insecure websockets to a
  /// server. Address should be the full URL of the server, i.e.
  /// "ws://127.0.0.1:12345"
  pub fn new_insecure_connector(address: &str) -> Self {
    ButtplugWebsocketClientTransport::create(address, false, false)
  }

  /// Creates a new connector for "wss://" addresses
  ///
  /// Returns a websocket connector for connecting over secure websockets to a
  /// server. Address should be the full URL of the server, i.e.
  /// "ws://127.0.0.1:12345". If `bypass_cert_verify` is true, then the
  /// certificate of the server will not be verified (useful for servers using
  /// self-signed certs).
  pub fn new_secure_connector(address: &str, bypass_cert_verify: bool) -> Self {
    ButtplugWebsocketClientTransport::create(address, true, bypass_cert_verify)
  }
}

impl ButtplugConnectorTransport for ButtplugWebsocketClientTransport {
  fn connect(
    &self,
    mut outgoing_receiver: Receiver<ButtplugSerializedMessage>,
    incoming_sender: Sender<ButtplugTransportIncomingMessage>,
  ) -> BoxFuture<'static, Result<(), ButtplugConnectorError>> {
    let disconnect_notifier = self.disconnect_notifier.clone();

    let address = self.address.clone();
    let should_use_tls = self.should_use_tls;
    let bypass_cert_verify = self.bypass_cert_verify;
    async move {
      let url = Url::parse(&address).expect("Should be checked before here");
      let stream_result = if should_use_tls {
        // If we're supposed to be a secure connection, generate a TLS connector
        // based on our certificate verfication needs. Otherwise, just pass None in
        // which case we won't wrap.
        let connector = if bypass_cert_verify {
          Some(Connector::Rustls(Arc::new(get_rustls_config_dangerous())))
        } else {
          None
        };
        connect_async_tls_with_config(&url, None, false, connector).await
      } else {
        connect_async(&url).await
      };

      match stream_result {
        Ok((stream, _)) => {
          let (mut writer, mut reader) = stream.split();

          buttplug_core::spawn!("ButtplugWebsocketClientTransport I/O",
            async move {
              loop {
                select! {
                  msg = outgoing_receiver.recv() => {
                    if let Some(msg) = msg {
                      let out_msg = match msg {
                        ButtplugSerializedMessage::Text(text) => Message::Text(text.into()),
                        ButtplugSerializedMessage::Binary(bin) => Message::Binary(bin.into()),
                      };
                      // TODO see what happens when we try to send to a remote that's closed connection.
                      writer.send(out_msg).await.expect("This should never fail?");
                    } else {
                      info!("Connector holding websocket dropped, returning");
                      let _ = writer
                        .send(Message::Close(Some(CloseFrame {
                          code: CloseCode::Normal,
                          reason: "Connector dropped".into(),
                        })))
                        .await;
                      writer.close().await.unwrap_or_else(|err| error!("{}", err));
                      if incoming_sender
                        .send(ButtplugTransportIncomingMessage::Close("Server closed connection".to_owned()))
                        .await
                        .is_err()
                      {
                        warn!("Websocket holder has closed, exiting websocket loop.");
                      }
                      return;
                    }
                  },
                  response = reader.next() => {
                    trace!("Websocket receiving: {:?}", response);
                    if response.is_none() {
                      info!("Connector holding websocket dropped, returning");
                      writer.close().await.unwrap_or_else(|err| error!("{}", err));
                      return;
                    }
                    match response.expect("Already checked for none.") {
                      Ok(msg) => match msg {
                        Message::Text(t) => {
                          if incoming_sender
                            .send(ButtplugTransportIncomingMessage::Message(
                              ButtplugSerializedMessage::Text(t.to_string()),
                            ))
                            .await
                            .is_err()
                          {
                            warn!("Websocket holder has closed, exiting websocket loop.");                                
                            return;
                          }
                        }
                        Message::Binary(v) => {
                          if incoming_sender
                            .send(ButtplugTransportIncomingMessage::Message(
                              ButtplugSerializedMessage::Binary(v.into()),
                            ))
                            .await
                            .is_err()
                          {
                            warn!("Websocket holder has closed, exiting websocket loop.");
                            return;
                          }
                        }
                        Message::Ping(data) => {
                          writer.send(Message::Pong(data)).await.expect("This should never fail?");
                        }
                        Message::Pong(_) => {}
                        Message::Frame(_) => {}
                        Message::Close(frame) => {
                          info!("Websocket has requested close.");
                          let close_msg = match frame {
                            Some(frame) if !frame.reason.is_empty() => {
                              format!("Server closed connection ({}: {})", frame.code, frame.reason)
                            }
                            Some(frame) => format!("Server closed connection ({})", frame.code),
                            None => "Server closed connection".to_owned(),
                          };
                          let _ = writer
                            .send(Message::Close(Some(CloseFrame {
                              code: CloseCode::Normal,
                              reason: "Client acknowledged close".into(),
                            })))
                            .await;
                          writer.close().await.unwrap_or_else(|err| error!("{}", err));
                          if incoming_sender
                            .send(ButtplugTransportIncomingMessage::Close(close_msg))
                            .await
                            .is_err()
                          {
                            warn!("Websocket holder has closed, exiting websocket loop.");
                            return;
                          }
                          return;
                        }
                      },
                      Err(err) => {
                        error!(
                          "Error in websocket client loop (assuming disconnect): {}",
                          err
                        );
                        break;
                      }
                    }
                  }
                  _ = disconnect_notifier.notified() => {
                    // If we can't close, just print the error to the logs but
                    // still break out of the loop.
                    //
                    // TODO Emit a full error here that should bubble up to the client.
                    info!("Websocket requested to disconnect.");
                    let _ = writer
                      .send(Message::Close(Some(CloseFrame {
                        code: CloseCode::Normal,
                        reason: "Client requested disconnect".into(),
                      })))
                      .await;
                    writer.close().await.unwrap_or_else(|err| error!("{}", err));
                    if incoming_sender
                      .send(ButtplugTransportIncomingMessage::Close("Disconnect notifier triggered, closed connection".to_owned()))
                      .await
                      .is_err()
                    {
                      warn!("Websocket holder has closed, exiting websocket loop.");
                      return;
                    }
                    return;
                  }
                }
              }
            }
          );
          Ok(())
        }
        Err(err) => Err(ButtplugConnectorError::TransportSpecificError(
              ButtplugConnectorTransportSpecificError::GenericNetworkError(err.to_string())
        )
),
      }
    }
    .boxed()
  }

  fn disconnect(self) -> ButtplugConnectorResultFuture {
    let disconnect_notifier = self.disconnect_notifier;
    async move {
      // If we can't send the message, we have no loop, so we're not connected.
      disconnect_notifier.notify_waiters();
      Ok(())
    }
    .boxed()
  }
}
