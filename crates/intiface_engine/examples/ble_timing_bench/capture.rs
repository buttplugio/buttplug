use std::{
  fmt::Debug,
  sync::{Arc, Mutex},
  time::Instant,
};

use serde_json::{Value, json};
use tracing::{
  Event, Subscriber,
  field::{Field, Visit},
};
use tracing_subscriber::{Layer, layer::Context, prelude::*};

struct Capture {
  origin: Instant,
  events: Arc<Mutex<Vec<Value>>>,
}

struct Fields(Value);

impl Visit for Fields {
  fn record_u64(&mut self, field: &Field, value: u64) {
    self.0[field.name()] = value.into();
  }

  fn record_bool(&mut self, field: &Field, value: bool) {
    self.0[field.name()] = value.into();
  }

  fn record_str(&mut self, field: &Field, value: &str) {
    self.0[field.name()] = value.into();
  }

  fn record_bytes(&mut self, field: &Field, value: &[u8]) {
    self.0[field.name()] = json!(value);
  }

  fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
    self.0[field.name()] = format!("{value:?}").into();
  }
}

impl<S: Subscriber> Layer<S> for Capture {
  fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
    let completed = self.origin.elapsed().as_secs_f64() * 1000.0;
    let mut fields = Fields(json!({}));
    event.record(&mut fields);
    let Fields(mut record) = fields;
    if let Some(ns) = record["elapsed_ns"].as_u64() {
      record["tx_started_at_ms"] = (completed - ns as f64 / 1e6).into();
      record["tx_completed_at_ms"] = completed.into();
    }
    self.events.lock().unwrap().push(record);
  }
}

pub fn install(origin: Instant) -> impl Fn() -> Vec<Value> {
  let events = Arc::new(Mutex::new(Vec::new()));
  let capture = Capture {
    origin,
    events: events.clone(),
  };
  let subscriber = tracing_subscriber::registry()
    .with(tracing_subscriber::filter::filter_fn(|meta| {
      meta.target() == "buttplug::ble_timing"
    }))
    .with(capture);
  #[cfg(not(test))]
  subscriber.init();
  #[cfg(test)]
  let guard = subscriber.set_default();
  move || {
    #[cfg(test)]
    let _guard = &guard;
    events.lock().unwrap().clone()
  }
}

#[test]
fn captures_binary_payload_and_write_fallback() {
  let snapshot = install(Instant::now());
  tracing::trace!(target: "buttplug::ble_timing", event = "tx", elapsed_ns = 1000u64,
    data = &[3u8, 0, 100, 96][..], requested_with_response = false, actual_with_response = true);
  let events = snapshot();
  assert_eq!(events[0]["data"], json!([3, 0, 100, 96]));
  assert_eq!(events[0]["actual_with_response"], true);
  assert!(events[0]["tx_started_at_ms"].as_f64() < events[0]["tx_completed_at_ms"].as_f64());
}
