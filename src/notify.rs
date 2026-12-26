//! The notification: one, replaced at each step (replaces_id), on the
//! session bus.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

const APP: &str = "garmin-sync";
const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Updates of the progress go at most this often.
const THROTTLE: Duration = Duration::from_millis(200);

pub struct Notifier {
    proxy: Option<Proxy<'static>>,
    /// The notification to replace: 0 before the first.
    id: u32,
    last: Option<Instant>,
}

impl Notifier {
    /// Without a session bus, the messages go only to the log.
    pub fn new() -> Notifier {
        let proxy = Connection::session()
            .and_then(|connection| Proxy::new(&connection, SERVICE, PATH, SERVICE));
        let proxy = match proxy {
            Ok(proxy) => Some(proxy),
            Err(error) => {
                log!("no notifications: {error}");
                None
            }
        };
        Notifier {
            proxy,
            id: 0,
            last: None,
        }
    }

    /// Shows the notification, or replaces it. `timeout_ms` 0: it stays.
    /// `percent`: the hint "value", a progress bar in the servers that
    /// have one.
    pub fn show(&mut self, summary: &str, body: &str, timeout_ms: i32, percent: Option<u8>) {
        self.send(summary, body, timeout_ms, percent);
    }

    /// As `show` without a timeout, at most every 200 ms.
    pub fn progress(&mut self, summary: &str, body: &str, percent: Option<u8>) {
        if self.last.is_some_and(|last| last.elapsed() < THROTTLE) {
            return;
        }
        self.send(summary, body, 0, percent);
    }

    fn send(&mut self, summary: &str, body: &str, timeout_ms: i32, percent: Option<u8>) {
        let Some(proxy) = &self.proxy else {
            return;
        };
        let mut hints: HashMap<&str, Value> = HashMap::new();
        if let Some(percent) = percent {
            hints.insert("value", Value::I32(i32::from(percent)));
        }
        let actions: Vec<&str> = Vec::new();
        let result = proxy.call::<_, _, u32>(
            "Notify",
            &(APP, self.id, "", summary, body, actions, hints, timeout_ms),
        );
        match result {
            Ok(id) => self.id = id,
            Err(error) => {
                log!("notification: {error}");
                self.proxy = None;
            }
        }
        self.last = Some(Instant::now());
    }
}
