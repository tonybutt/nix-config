//! Subscribe to a BLE heart-rate monitor through `BlueZ` over D-Bus.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::heart::{self, HeartHandle};

const HEART_RATE_UUID: &str = "00002a37-0000-1000-8000-00805f9b34fb";
const BLUEZ: &str = "org.bluez";
const CHAR_IFACE: &str = "org.bluez.GattCharacteristic1";
const DEVICE_IFACE: &str = "org.bluez.Device1";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const RETRY_DELAY: Duration = Duration::from_secs(10);
const SILENCE_LIMIT: Duration = Duration::from_secs(30);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);
const RESOLVE_POLL: Duration = Duration::from_millis(500);

type Managed = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

/// `AA:BB:..` as it appears in a `BlueZ` object path segment (`dev_AA_BB_..`).
fn mac_segment(mac: &str) -> String {
    format!("dev_{}", mac.replace(':', "_"))
}

/// Pick the 0x2A37 characteristic path, optionally restricted to `device` (MAC).
#[must_use]
pub fn find_characteristic(
    objects: &[(String, String, Option<String>)],
    device: Option<&str>,
) -> Option<String> {
    let want = device.map(mac_segment);
    objects
        .iter()
        .filter(|(_, uuid, _)| uuid.eq_ignore_ascii_case(HEART_RATE_UUID))
        .find(|(path, _, _)| {
            want.as_ref()
                .is_none_or(|w| path.split('/').any(|seg| seg.eq_ignore_ascii_case(w)))
        })
        .map(|(path, _, _)| path.clone())
}

/// Start the reader thread; the handle reports the latest heart rate.
#[must_use]
pub fn spawn(device: Option<String>) -> HeartHandle {
    let handle = HeartHandle::default();
    let shared = handle.clone();
    let started = thread::Builder::new()
        .name("heart-reader".into())
        .spawn(move || {
            loop {
                if let Err(e) = run(device.as_deref(), &shared) {
                    tracing::warn!(error = %e, "heart rate reader ended");
                }
                shared.set(None);
                thread::sleep(RETRY_DELAY);
            }
        });
    if let Err(e) = started {
        tracing::warn!(error = %e, "could not start heart rate thread");
    }
    handle
}

/// All GATT characteristics `BlueZ` currently exposes, as `(path, uuid, None)`.
fn list_characteristics(conn: &Connection) -> zbus::Result<Vec<(String, String, Option<String>)>> {
    let proxy = Proxy::new(conn, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager")?;
    let managed: Managed = proxy.call("GetManagedObjects", &())?;
    Ok(managed
        .into_iter()
        .filter_map(|(path, ifaces)| {
            let uuid = ifaces.get(CHAR_IFACE)?.get("UUID")?;
            let uuid = String::try_from(uuid.try_clone().ok()?).ok()?;
            Some((path.to_string(), uuid.to_lowercase(), None))
        })
        .collect())
}

/// `(path, Address)` for every `org.bluez.Device1` object `BlueZ` exposes.
fn list_devices(conn: &Connection) -> zbus::Result<Vec<(String, String)>> {
    let proxy = Proxy::new(conn, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager")?;
    let managed: Managed = proxy.call("GetManagedObjects", &())?;
    Ok(managed
        .into_iter()
        .filter_map(|(path, ifaces)| {
            let addr = ifaces.get(DEVICE_IFACE)?.get("Address")?;
            let addr = String::try_from(addr.try_clone().ok()?).ok()?;
            Some((path.to_string(), addr))
        })
        .collect())
}

/// The `Device1` path whose `Address` equals `mac`, ignoring case.
#[must_use]
pub fn device_path_for(devices: &[(String, String)], mac: &str) -> Option<String> {
    devices
        .iter()
        .find(|(_, addr)| addr.eq_ignore_ascii_case(mac))
        .map(|(path, _)| path.clone())
}

/// The device object path of a characteristic path (drops `/serviceX/charY`).
#[must_use]
pub fn device_path(char_path: &str) -> Option<&str> {
    let mut segs = char_path.rsplitn(3, '/');
    let _char = segs.next()?;
    let _service = segs.next()?;
    segs.next().filter(|dev| dev.contains('/'))
}

/// Whether a `Device1` changed-properties map reports `Connected = false`.
#[must_use]
pub fn is_disconnect<S: std::hash::BuildHasher>(changed: &HashMap<String, OwnedValue, S>) -> bool {
    changed
        .get("Connected")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| bool::try_from(v).ok())
        == Some(false)
}

/// Poll `ServicesResolved` on `dev` until true or the bound elapses.
fn wait_services_resolved(conn: &Connection, dev: &str) -> zbus::Result<()> {
    let props = Proxy::new(conn, BLUEZ, dev, PROPS_IFACE)?;
    let deadline = Instant::now() + RESOLVE_TIMEOUT;
    loop {
        let v: OwnedValue = props.call("Get", &(DEVICE_IFACE, "ServicesResolved"))?;
        if bool::try_from(v).unwrap_or(false) || Instant::now() >= deadline {
            return Ok(());
        }
        thread::sleep(RESOLVE_POLL);
    }
}

/// Locate the characteristic, asking `BlueZ` to connect `device` once if needed.
fn locate(conn: &Connection, device: Option<&str>) -> zbus::Result<Option<String>> {
    let found = find_characteristic(&list_characteristics(conn)?, device);
    if found.is_some() {
        return Ok(found);
    }
    let Some(mac) = device else { return Ok(None) };
    let Some(path) = device_path_for(&list_devices(conn)?, mac) else {
        return Err(lost(&format!("bluez has no device with address {mac}")));
    };
    let dev = Proxy::new(conn, BLUEZ, path.as_str(), DEVICE_IFACE)?;
    dev.call::<_, _, ()>("Connect", &())?;
    wait_services_resolved(conn, &path)?;
    Ok(find_characteristic(&list_characteristics(conn)?, device))
}

/// What the signal reader thread reports to the session loop.
enum Event {
    Reading(Option<u16>),
    Lost(&'static str),
}

/// Map one `BlueZ` signal to an event for the watched characteristic/device.
fn classify(msg: &zbus::Message, char_path: &str, dev_path: Option<&str>) -> Option<Event> {
    let header = msg.header();
    let member = header.member()?.as_str();
    let from = header.path().map(zbus::zvariant::ObjectPath::as_str);
    let body = msg.body();
    match member {
        "PropertiesChanged" => {
            let (iface, changed, _) = body
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                .ok()?;
            if iface == CHAR_IFACE && from == Some(char_path) {
                let bytes = Vec::<u8>::try_from(changed.get("Value")?.try_clone().ok()?).ok()?;
                Some(Event::Reading(heart::parse_measurement(&bytes)))
            } else if iface == DEVICE_IFACE && from == dev_path && is_disconnect(&changed) {
                Some(Event::Lost("device disconnected"))
            } else {
                None
            }
        }
        "InterfacesRemoved" => {
            let (removed, _) = body.deserialize::<(OwnedObjectPath, Vec<String>)>().ok()?;
            let removed = removed.as_str();
            (removed == char_path || dev_path == Some(removed))
                .then_some(Event::Lost("characteristic removed"))
        }
        _ => None,
    }
}

fn lost(why: &str) -> zbus::Error {
    zbus::Error::Failure(why.into())
}

/// One subscription: runs until the link is lost or goes silent.
fn run(device: Option<&str>, shared: &HeartHandle) -> zbus::Result<()> {
    // The notify session lives only as long as this connection.
    let conn = Connection::system()?;
    let result = session(&conn, device, shared);
    // Closing ends the reader thread's signal stream.
    if let Err(e) = conn.close() {
        tracing::debug!(error = %e, "closing bus connection");
    }
    result
}

fn session(conn: &Connection, device: Option<&str>, shared: &HeartHandle) -> zbus::Result<()> {
    let Some(path) = locate(conn, device)? else {
        return Err(lost("no heart rate characteristic found"));
    };
    let dev_path = device_path(&path).map(str::to_owned);
    // Subscribe before StartNotify so no early notification is missed.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(BLUEZ)?
        .build();
    let signals = MessageIterator::for_match_rule(rule, conn, None)?;
    let (tx, rx) = mpsc::channel();
    let watched = path.clone();
    thread::Builder::new()
        .name("heart-signals".into())
        .spawn(move || {
            for msg in signals.flatten() {
                if let Some(ev) = classify(&msg, &watched, dev_path.as_deref())
                    && tx.send(ev).is_err()
                {
                    break;
                }
            }
        })
        .map_err(|e| lost(&e.to_string()))?;
    let chr = Proxy::new(conn, BLUEZ, path.as_str(), CHAR_IFACE)?;
    chr.call::<_, _, ()>("StartNotify", &())?;
    tracing::info!(path = %path, "heart rate notifications started");
    let mut last_valid = Instant::now();
    loop {
        let left = SILENCE_LIMIT
            .checked_sub(last_valid.elapsed())
            .ok_or_else(|| lost("no heart rate reading for 30 s"))?;
        match rx.recv_timeout(left) {
            Ok(Event::Reading(bpm)) => {
                if bpm.is_some() {
                    last_valid = Instant::now();
                }
                shared.set(bpm);
            }
            Ok(Event::Lost(why)) => return Err(lost(why)),
            Err(RecvTimeoutError::Timeout) => {
                return Err(lost("no heart rate reading for 30 s"));
            }
            Err(RecvTimeoutError::Disconnected) => return Err(lost("signal stream ended")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HR: &str = "00002a37-0000-1000-8000-00805f9b34fb";
    fn obj(path: &str, uuid: &str) -> (String, String, Option<String>) {
        (path.into(), uuid.into(), None)
    }
    #[test]
    fn find_matches_mac() {
        let objs = [
            obj(
                "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0010/char0011",
                "00002a19-0000-1000-8000-00805f9b34fb",
            ),
            obj(
                "/org/bluez/hci0/dev_90_F1_57_1B_4A_2C/service0030/char0031",
                HR,
            ),
        ];
        assert_eq!(
            find_characteristic(&objs, Some("90:f1:57:1b:4a:2c")).as_deref(),
            Some("/org/bluez/hci0/dev_90_F1_57_1B_4A_2C/service0030/char0031")
        );
    }
    #[test]
    fn find_ignores_other_device() {
        let objs = [obj(
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0030/char0031",
            HR,
        )];
        assert_eq!(find_characteristic(&objs, Some("90:F1:57:1B:4A:2C")), None);
    }
    #[test]
    fn find_any_without_mac() {
        let objs = [obj(
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/service0030/char0031",
            HR,
        )];
        assert!(find_characteristic(&objs, None).is_some());
    }
    #[test]
    fn find_none_when_absent() {
        assert_eq!(find_characteristic(&[], None), None);
    }
    #[test]
    fn device_path_strips_service_and_char() {
        assert_eq!(
            device_path("/org/bluez/hci0/dev_90_F1_57_1B_4A_2C/service0030/char0031"),
            Some("/org/bluez/hci0/dev_90_F1_57_1B_4A_2C")
        );
        assert_eq!(device_path("/org/bluez"), None);
    }
    fn conn_map(connected: Option<bool>) -> HashMap<String, OwnedValue> {
        let mut m = HashMap::new();
        if let Some(c) = connected {
            m.insert("Connected".to_string(), OwnedValue::from(c));
        }
        m
    }
    #[test]
    fn disconnect_only_when_connected_false() {
        assert!(is_disconnect(&conn_map(Some(false))));
        assert!(!is_disconnect(&conn_map(Some(true))));
        assert!(!is_disconnect(&conn_map(None)));
    }
    #[test]
    fn device_path_for_matches_address_any_case() {
        let devs = [(
            "/org/bluez/hci1/dev_90_F1_57_1B_4A_2C".to_string(),
            "90:F1:57:1B:4A:2C".to_string(),
        )];
        assert_eq!(
            device_path_for(&devs, "90:f1:57:1b:4a:2c").as_deref(),
            Some("/org/bluez/hci1/dev_90_F1_57_1B_4A_2C")
        );
        assert_eq!(device_path_for(&devs, "AA:BB:CC:DD:EE:FF"), None);
    }
}
