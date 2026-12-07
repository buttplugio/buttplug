// StopCmd on The Handy (firmware 4): the linear feature must get a real stop (RequestHspStop on the
// default HSP stream, RequestHdspStop with BUTTPLUG_HANDY_HSP=0), and the command sent before the stop
// must not be deduplicated away when the client repeats it.

mod util;

use buttplug_client::{
  ButtplugClient, ButtplugClientEvent,
  device::{ClientDeviceCommandValue, ClientDeviceOutputCommand},
};
use buttplug_client_in_process::ButtplugInProcessClientConnectorBuilder;
use buttplug_core::message::OutputType;
use buttplug_server::device::ServerDeviceManagerBuilder;
use buttplug_server::{
  ButtplugServerBuilder,
  device::hardware::{HardwareCommand, HardwareWriteCmd},
};
use buttplug_server_device_config::load_protocol_configs;
use futures::StreamExt;
use std::time::Duration;
use tokio::time::timeout;
use util::{
  TestDeviceChannelHost, TestDeviceCommunicationManagerBuilder, TestHardwareEvent,
  test_device_manager::TestDeviceIdentifier,
};

// Protobuf tags inside handy_rpc.Request: field number << 3 | 2 (length delimited), as varint.
const TAG_XPT_SET: [u8; 2] = [0xC2, 0x2E]; // 744 RequestHdspXpTSet
const TAG_HDSP_STOP: [u8; 3] = [0xD2, 0x2E, 0x00]; // 746 RequestHdspStop, empty body
const TAG_HSP_ADD: [u8; 2] = [0xEA, 0x35]; // 861 RequestHspAdd
const TAG_HSP_STOP: [u8; 3] = [0x82, 0x36, 0x00]; // 864 RequestHspStop, empty body

/// Same parsing as the engine: only explicit off values switch the HSP stream off.
fn hsp() -> bool {
  !matches!(
    std::env::var("BUTTPLUG_HANDY_HSP")
      .map(|v| v.trim().to_ascii_lowercase())
      .as_deref(),
    Ok("0" | "false" | "no" | "off")
  )
}

fn move_tag() -> &'static [u8] {
  if hsp() { &TAG_HSP_ADD } else { &TAG_XPT_SET }
}

fn stop_tag() -> &'static [u8] {
  if hsp() { &TAG_HSP_STOP } else { &TAG_HDSP_STOP }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
  haystack.windows(needle.len()).any(|w| w == needle)
}

async fn recv_write(channel: &mut TestDeviceChannelHost) -> HardwareWriteCmd {
  loop {
    let cmd = timeout(Duration::from_millis(500), channel.receiver.recv())
      .await
      .expect("timed out waiting for hardware command")
      .expect("hardware command channel closed");
    if let HardwareCommand::Write(cmd) = cmd {
      return cmd;
    }
  }
}

async fn recv_write_with(channel: &mut TestDeviceChannelHost, needle: &[u8]) -> HardwareWriteCmd {
  loop {
    let cmd = recv_write(channel).await;
    if contains(cmd.data(), needle) {
      return cmd;
    }
  }
}

/// No write containing `needle` for 250 ms (keepalive pings may pass).
async fn expect_no_write_with(channel: &mut TestDeviceChannelHost, needle: &[u8]) {
  let deadline = tokio::time::Instant::now() + Duration::from_millis(250);
  loop {
    match tokio::time::timeout_at(deadline, channel.receiver.recv()).await {
      Ok(Some(HardwareCommand::Write(cmd))) if contains(cmd.data(), needle) => {
        panic!("unexpected write: {:02X?}", cmd.data())
      }
      Ok(Some(_)) => continue,
      Ok(None) => panic!("hardware command channel closed"),
      Err(_) => return,
    }
  }
}

fn notification() -> TestHardwareEvent {
  serde_yaml::from_str("!Notifications\n- endpoint: rx\n  data: [8, 2]\n")
    .expect("test notification should deserialize")
}

async fn handy() -> (ButtplugClient, TestDeviceChannelHost) {
  let dcm = load_protocol_configs(&None, &None, false)
    .unwrap()
    .finish()
    .unwrap();
  let mut test_device_builder = TestDeviceCommunicationManagerBuilder::default();
  let mut device_channel = test_device_builder.add_test_device(&TestDeviceIdentifier::new(
    "OHD_hw0_0123456789ab",
    Some("thehandy-v3-stop-test".to_owned()),
  ));
  let dm = ServerDeviceManagerBuilder::new(dcm)
    .comm_manager(test_device_builder)
    .finish()
    .unwrap();
  let server = ButtplugServerBuilder::new(dm).finish().unwrap();
  let client = ButtplugClient::new("Test Client");
  let connector = ButtplugInProcessClientConnectorBuilder::default()
    .server(server)
    .finish();
  client.connect(connector).await.unwrap();
  let mut event_stream = client.event_stream();
  client.start_scanning().await.unwrap();

  // The initializer sends two requests and waits for an answer to each.
  for _ in 0..2 {
    let _request = recv_write(&mut device_channel).await;
    device_channel.sender.send(notification()).await.unwrap();
  }
  loop {
    match timeout(Duration::from_millis(1000), event_stream.next()).await {
      Ok(Some(ButtplugClientEvent::DeviceAdded(_))) => break,
      Ok(Some(_)) => continue,
      Ok(None) => panic!("client event stream closed"),
      Err(_) => panic!("timed out waiting for device"),
    }
  }
  (client, device_channel)
}

fn stroke(position: i32, duration: u32) -> ClientDeviceOutputCommand {
  ClientDeviceOutputCommand::HwPositionWithDuration(
    ClientDeviceCommandValue::Steps(position),
    duration,
  )
}

#[tokio::test]
async fn stop_halts_the_slider_and_the_same_move_is_sent_again_afterwards() {
  let (client, mut channel) = handy().await;
  let device = client.devices().get(&0).expect("device 0").clone();
  let feature = device
    .outputs(OutputType::HwPositionWithDuration)
    .first()
    .expect("The Handy should expose position-with-duration")
    .clone();

  feature.run_output(&stroke(100, 4000)).await.unwrap();
  let first = recv_write_with(&mut channel, move_tag()).await;

  // Identical command while the move runs: deduplicated on HDSP. On the HSP stream it is the next point
  // (a hold or a peak repeats position and duration) and must go out.
  feature.run_output(&stroke(100, 4000)).await.unwrap();
  if hsp() {
    recv_write_with(&mut channel, move_tag()).await;
  } else {
    expect_no_write_with(&mut channel, move_tag()).await;
  }

  device.stop().await.unwrap();
  let stop = recv_write_with(&mut channel, stop_tag()).await;
  assert!(stop.write_with_response(), "a stop must be acknowledged");
  assert!(!contains(stop.data(), move_tag()));

  // Resume: the very same command must reach the hardware again, the slider is not on its way any more.
  feature.run_output(&stroke(100, 4000)).await.unwrap();
  let again = recv_write_with(&mut channel, move_tag()).await;
  assert_eq!(first.data().len(), again.data().len());
}

#[tokio::test]
async fn every_stop_is_sent_even_without_a_move_in_between() {
  let (client, mut channel) = handy().await;
  let device = client.devices().get(&0).expect("device 0").clone();
  for _ in 0..2 {
    device.stop().await.unwrap();
    recv_write_with(&mut channel, stop_tag()).await;
  }
}

#[tokio::test]
async fn stop_all_devices_halts_the_slider() {
  let (client, mut channel) = handy().await;
  client.stop_all_devices().await.unwrap();
  recv_write_with(&mut channel, stop_tag()).await;
}

#[tokio::test]
async fn hsp_stream_holds_after_the_last_move() {
  if !hsp() {
    return;
  }
  let (client, mut channel) = handy().await;
  let device = client.devices().get(&0).expect("device 0").clone();
  let feature = device
    .outputs(OutputType::HwPositionWithDuration)
    .first()
    .expect("The Handy should expose position-with-duration")
    .clone();
  feature.run_output(&stroke(30, 100)).await.unwrap();
  let start = recv_write_with(&mut channel, &TAG_HSP_ADD).await;
  assert!(
    !start.write_with_response(),
    "stream packets are written without response"
  );
  // No follow-up: the watchdog writes the hold (flush + points + hold point) and restarts playback.
  let hold = recv_write_with(&mut channel, &TAG_HSP_ADD).await;
  assert!(
    hold.data().len() > start.data().len(),
    "hold carries the extra hold point"
  );
  expect_no_write_with(&mut channel, &TAG_HSP_ADD).await;
}

#[tokio::test]
async fn hsp_stream_gets_repeated_points() {
  if !hsp() {
    return;
  }
  let (client, mut channel) = handy().await;
  let device = client.devices().get(&0).expect("device 0").clone();
  let feature = device
    .outputs(OutputType::HwPositionWithDuration)
    .first()
    .expect("The Handy should expose position-with-duration")
    .clone();
  for _ in 0..3 {
    feature.run_output(&stroke(61, 100)).await.unwrap();
    recv_write_with(&mut channel, &TAG_HSP_ADD).await;
  }
}
