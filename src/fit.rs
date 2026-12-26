//! A FIT file to the data of this program: the file_id, the sessions (the
//! activities), the records (the samples) and all the other messages.
//! fitparser decodes the file with the Garmin profile: scales and offsets
//! are applied, enums are names, timestamps are dates; a message or a field
//! that the profile does not know keeps its number as its name.

use std::collections::HashSet;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use fitparser::profile::MesgNum;
use fitparser::{FitDataField, FitDataRecord, Value};
use serde_json::{Map, Value as Json};
use sha2::{Digest, Sha256};

/// 1989-12-31T00:00:00Z, the epoch of FIT, in Unix seconds.
pub const FIT_EPOCH: i64 = 631_065_600;

/// The message file_id: what the file is and which device wrote it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FileId {
    pub file_type: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<u32>,
    /// Unix seconds.
    pub time_created: Option<i64>,
}

/// A session: one activity (a multisport activity has one for each sport).
/// Times in Unix seconds, distances in m, speeds in m/s.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub start_time: i64,
    /// The start plus the elapsed time; the time of the message without it.
    pub end_time: i64,
    pub sport: Option<String>,
    pub sub_sport: Option<String>,
    pub total_elapsed_time: Option<f64>,
    pub total_timer_time: Option<f64>,
    pub total_distance: Option<f64>,
    pub total_calories: Option<i64>,
    pub total_ascent: Option<i64>,
    pub total_descent: Option<i64>,
    pub avg_speed: Option<f64>,
    pub max_speed: Option<f64>,
    pub avg_heart_rate: Option<i64>,
    pub max_heart_rate: Option<i64>,
    pub avg_cadence: Option<i64>,
    pub max_cadence: Option<i64>,
    pub avg_power: Option<i64>,
    pub max_power: Option<i64>,
    pub normalized_power: Option<i64>,
    /// The other fields of the message, as JSON.
    pub extra: Option<String>,
}

/// A record: the measures of one moment. Positions in degrees.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub timestamp: i64,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub distance: Option<f64>,
    pub altitude: Option<f64>,
    pub speed: Option<f64>,
    pub heart_rate: Option<i64>,
    pub cadence: Option<i64>,
    pub power: Option<i64>,
    pub temperature: Option<i64>,
    pub extra: Option<String>,
}

/// Any message but a record, as data: the table `messages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The name of the message in the profile, or its number.
    pub kind: String,
    /// Unix seconds; 0 when the message has no time.
    pub timestamp: i64,
    /// The fields, as a JSON object: the names of the profile, the times as
    /// Unix seconds.
    pub fields: String,
    /// The first 16 bytes of the SHA-256 of the kind and the fields: the
    /// same data in two files has one digest.
    pub digest: [u8; 16],
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub file_id: FileId,
    pub sessions: Vec<Session>,
    pub samples: Vec<Sample>,
    pub messages: Vec<Message>,
}

/// Decodes the file. The error is the text of fitparser (a file that is not
/// FIT, a wrong CRC, a cut file).
pub fn parse_file(path: &Path) -> Result<Parsed, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(file);
    let records = fitparser::from_reader(&mut reader).map_err(|e| e.to_string())?;
    Ok(parse_records(&records))
}

pub fn parse_records(records: &[FitDataRecord]) -> Parsed {
    let mut parsed = Parsed::default();
    // The last full time of the file: a monitoring message gives only the
    // low 16 bits of its time.
    let mut last_timestamp: Option<i64> = None;
    for record in records {
        let fields = record.fields();
        let full = timestamp_field(fields, "timestamp");
        if full.is_some() {
            last_timestamp = full;
        }
        match record.kind() {
            MesgNum::FileId => parsed.file_id = file_id(fields),
            MesgNum::Session => parsed.sessions.extend(session(fields)),
            MesgNum::Record => {
                parsed.samples.extend(sample(fields));
                continue;
            }
            _ => {}
        }
        let timestamp = full
            .or_else(|| timestamp_field(fields, "stress_level_time"))
            .or_else(|| timestamp_field(fields, "update_time"))
            .or_else(|| timestamp_16(fields, last_timestamp))
            .unwrap_or(0);
        parsed
            .messages
            .push(message(record.kind(), timestamp, fields));
    }
    parsed.sessions.sort_by_key(|session| session.start_time);
    parsed.samples.sort_by_key(|sample| sample.timestamp);
    parsed
}

fn file_id(fields: &[FitDataField]) -> FileId {
    let mut fields = Fields::new(fields);
    FileId {
        file_type: fields.text("type"),
        manufacturer: fields.text("manufacturer"),
        product: fields
            .text("garmin_product")
            .or_else(|| fields.text("product")),
        serial: fields.number("serial_number").map(|n| n as u32),
        time_created: fields.timestamp("time_created"),
    }
}

fn session(fields: &[FitDataField]) -> Option<Session> {
    let mut fields = Fields::new(fields);
    let start_time = fields.timestamp("start_time")?;
    let timestamp = fields.timestamp("timestamp");
    let total_elapsed_time = fields.number("total_elapsed_time");
    let end_time = match total_elapsed_time {
        Some(elapsed) => start_time + elapsed.round() as i64,
        None => timestamp.unwrap_or(start_time),
    };
    Some(Session {
        start_time,
        end_time,
        sport: fields.text("sport"),
        sub_sport: fields.text("sub_sport"),
        total_elapsed_time,
        total_timer_time: fields.number("total_timer_time"),
        total_distance: fields.number("total_distance"),
        total_calories: fields.integer("total_calories"),
        total_ascent: fields.integer("total_ascent"),
        total_descent: fields.integer("total_descent"),
        avg_speed: fields.first_number(&["enhanced_avg_speed", "avg_speed"]),
        max_speed: fields.first_number(&["enhanced_max_speed", "max_speed"]),
        avg_heart_rate: fields.integer("avg_heart_rate"),
        max_heart_rate: fields.integer("max_heart_rate"),
        avg_cadence: fields.integer("avg_cadence"),
        max_cadence: fields.integer("max_cadence"),
        avg_power: fields.integer("avg_power"),
        max_power: fields.integer("max_power"),
        normalized_power: fields.integer("normalized_power"),
        extra: fields.extra(),
    })
}

fn sample(fields: &[FitDataField]) -> Option<Sample> {
    let mut fields = Fields::new(fields);
    let timestamp = fields.timestamp("timestamp")?;
    Some(Sample {
        timestamp,
        latitude: fields.position("position_lat"),
        longitude: fields.position("position_long"),
        distance: fields.number("distance"),
        altitude: fields.first_number(&["enhanced_altitude", "altitude"]),
        speed: fields.first_number(&["enhanced_speed", "speed"]),
        heart_rate: fields.integer("heart_rate"),
        cadence: fields.integer("cadence"),
        power: fields.integer("power"),
        temperature: fields.integer("temperature"),
        extra: fields.extra(),
    })
}

fn message(kind: MesgNum, timestamp: i64, fields: &[FitDataField]) -> Message {
    let mut map = Map::new();
    for field in fields {
        map.insert(field.name().to_string(), json(field.value()));
    }
    let kind = kind.to_string();
    // serde_json sorts the names: the same fields give the same text.
    let fields = Json::Object(map).to_string();
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(b"\n");
    hasher.update(fields.as_bytes());
    let hash = hasher.finalize();
    let mut digest = [0u8; 16];
    digest.copy_from_slice(&hash[..16]);
    Message {
        kind,
        timestamp,
        fields,
        digest,
    }
}

fn timestamp_field(fields: &[FitDataField], name: &str) -> Option<i64> {
    match fields.iter().find(|field| field.name() == name)?.value() {
        Value::Timestamp(time) => Some(time.timestamp()),
        _ => None,
    }
}

/// The time of a message with only the low 16 bits of it (`timestamp_16`
/// of monitoring): the last full time of the file, moved forward to those
/// bits, as the FIT SDK does.
fn timestamp_16(fields: &[FitDataField], last: Option<i64>) -> Option<i64> {
    let low = fields
        .iter()
        .find(|field| field.name() == "timestamp_16")
        .and_then(|field| number(field.value()))? as u32;
    let last_fit = u32::try_from(last? - FIT_EPOCH).ok()?;
    let fit = last_fit.wrapping_add(low.wrapping_sub(last_fit & 0xFFFF) & 0xFFFF);
    Some(i64::from(fit) + FIT_EPOCH)
}

/// The fields of a message. Each read marks the field as used; `extra` is
/// the JSON of the fields that no read took.
struct Fields<'a> {
    fields: &'a [FitDataField],
    used: HashSet<&'a str>,
}

impl<'a> Fields<'a> {
    fn new(fields: &'a [FitDataField]) -> Fields<'a> {
        Fields {
            fields,
            used: HashSet::new(),
        }
    }

    fn field(&mut self, name: &str) -> Option<&'a FitDataField> {
        let field = self.fields.iter().find(|field| field.name() == name)?;
        self.used.insert(field.name());
        Some(field)
    }

    fn number(&mut self, name: &str) -> Option<f64> {
        self.field(name).and_then(|field| number(field.value()))
    }

    fn integer(&mut self, name: &str) -> Option<i64> {
        self.number(name).map(|n| n.round() as i64)
    }

    /// The first of `names` that has a number; the others are used too, so
    /// `speed` does not go to the extra fields beside `enhanced_speed`.
    fn first_number(&mut self, names: &[&str]) -> Option<f64> {
        let mut first = None;
        for name in names {
            let value = self.number(name);
            if first.is_none() {
                first = value;
            }
        }
        first
    }

    fn text(&mut self, name: &str) -> Option<String> {
        match self.field(name)?.value() {
            Value::String(text) => Some(text.clone()),
            other => Some(other.to_string()),
        }
    }

    fn timestamp(&mut self, name: &str) -> Option<i64> {
        match self.field(name)?.value() {
            Value::Timestamp(time) => Some(time.timestamp()),
            _ => None,
        }
    }

    /// A position in degrees. The profile keeps positions in semicircles:
    /// 2^31 semicircles are 180 degrees.
    fn position(&mut self, name: &str) -> Option<f64> {
        let field = self.field(name)?;
        let value = number(field.value())?;
        Some(if field.units() == "semicircles" {
            value * (180.0 / 2_147_483_648.0)
        } else {
            value
        })
    }

    fn extra(&self) -> Option<String> {
        let mut map = Map::new();
        for field in self.fields {
            if self.used.contains(field.name()) {
                continue;
            }
            map.insert(field.name().to_string(), json(field.value()));
        }
        if map.is_empty() {
            None
        } else {
            Some(Json::Object(map).to_string())
        }
    }
}

fn number(value: &Value) -> Option<f64> {
    Some(match value {
        Value::Byte(n) | Value::UInt8(n) | Value::UInt8z(n) | Value::Enum(n) => f64::from(*n),
        Value::SInt8(n) => f64::from(*n),
        Value::SInt16(n) => f64::from(*n),
        Value::UInt16(n) | Value::UInt16z(n) => f64::from(*n),
        Value::SInt32(n) => f64::from(*n),
        Value::UInt32(n) | Value::UInt32z(n) => f64::from(*n),
        Value::SInt64(n) => *n as f64,
        Value::UInt64(n) | Value::UInt64z(n) => *n as f64,
        Value::Float32(n) => f64::from(*n),
        Value::Float64(n) => *n,
        Value::Timestamp(_) | Value::String(_) | Value::Array(_) | Value::Invalid => return None,
    })
}

/// A value as JSON: a time as Unix seconds, numbers as numbers, an enum as
/// its name, an array as an array.
fn json(value: &Value) -> Json {
    match value {
        Value::Timestamp(time) => Json::from(time.timestamp()),
        Value::Byte(n) | Value::UInt8(n) | Value::UInt8z(n) | Value::Enum(n) => Json::from(*n),
        Value::SInt8(n) => Json::from(*n),
        Value::SInt16(n) => Json::from(*n),
        Value::UInt16(n) | Value::UInt16z(n) => Json::from(*n),
        Value::SInt32(n) => Json::from(*n),
        Value::UInt32(n) | Value::UInt32z(n) => Json::from(*n),
        Value::SInt64(n) => Json::from(*n),
        Value::UInt64(n) | Value::UInt64z(n) => Json::from(*n),
        Value::Float32(n) => Json::from(*n),
        Value::Float64(n) => Json::from(*n),
        Value::String(text) => Json::from(text.as_str()),
        Value::Array(items) => Json::Array(items.iter().map(json).collect()),
        Value::Invalid => Json::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit_writer;
    use crate::testutil::TempDir;
    use std::fs;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    fn kinds<'a>(parsed: &'a Parsed, kind: &str) -> Vec<&'a Message> {
        parsed.messages.iter().filter(|m| m.kind == kind).collect()
    }

    #[test]
    fn a_ride_of_a_fenix_5() {
        let parsed = parse_file(&fixture("garmin-fenix-5-bike.fit")).unwrap();
        assert_eq!(parsed.file_id.file_type.as_deref(), Some("activity"));
        assert_eq!(parsed.file_id.manufacturer.as_deref(), Some("garmin"));
        assert!(parsed.file_id.serial.is_some());
        assert_eq!(parsed.sessions.len(), 1);
        let session = &parsed.sessions[0];
        assert_eq!(session.sport.as_deref(), Some("cycling"));
        assert!(session.total_distance.unwrap() > 0.0);
        assert!(session.end_time > session.start_time);
        assert!(!parsed.samples.is_empty());
        let first = &parsed.samples[0];
        assert!(first.timestamp >= session.start_time - 60);
        let with_position = parsed
            .samples
            .iter()
            .find(|s| s.latitude.is_some())
            .unwrap();
        assert!(with_position.latitude.unwrap().abs() <= 90.0);
        assert!(with_position.longitude.unwrap().abs() <= 180.0);
        assert!(parsed
            .samples
            .windows(2)
            .all(|w| w[0].timestamp <= w[1].timestamp));
        // The messages: every kind but the records; the names of the profile
        // or the number; the times of the session as Unix seconds.
        assert!(kinds(&parsed, "record").is_empty());
        assert_eq!(kinds(&parsed, "session").len(), 1);
        assert_eq!(kinds(&parsed, "device_info").len(), 10);
        assert_eq!(kinds(&parsed, "233").len(), 93);
        let session_message = kinds(&parsed, "session")[0];
        let fields: Json = serde_json::from_str(&session_message.fields).unwrap();
        assert_eq!(fields["timestamp"], Json::from(session_message.timestamp));
        assert!(session_message.timestamp >= session.end_time);
        assert_eq!(fields["start_time"], Json::from(session.start_time));
        assert_eq!(fields["sport"], Json::from("cycling"));
    }

    #[test]
    fn the_activity_of_the_sdk() {
        let parsed = parse_file(&fixture("Activity.fit")).unwrap();
        assert_eq!(parsed.file_id.file_type.as_deref(), Some("activity"));
        assert_eq!(parsed.sessions.len(), 1);
        assert!(!parsed.samples.is_empty());
    }

    #[test]
    fn a_monitoring_file_gets_the_full_time_of_each_message() {
        let parsed = parse_file(&fixture("MonitoringFile.fit")).unwrap();
        assert_eq!(parsed.file_id.file_type.as_deref(), Some("monitoring_b"));
        assert!(parsed.sessions.is_empty() && parsed.samples.is_empty());
        let monitoring = kinds(&parsed, "monitoring");
        assert_eq!(monitoring.len(), 337);
        // The file has 15 events with a full time; every monitoring message
        // has a time from them, and the times go forward.
        let events = kinds(&parsed, "event");
        assert_eq!(events.len(), 15);
        let first_event = events.iter().map(|m| m.timestamp).min().unwrap();
        let last_event = events.iter().map(|m| m.timestamp).max().unwrap();
        assert!(monitoring.iter().all(|m| m.timestamp > 0));
        assert!(monitoring
            .iter()
            .all(|m| m.timestamp >= first_event - 65_536 && m.timestamp <= last_event + 65_536));
        assert!(monitoring
            .windows(2)
            .all(|w| w[0].timestamp <= w[1].timestamp));
        let fields: Json = serde_json::from_str(&monitoring[0].fields).unwrap();
        assert_eq!(fields["activity_type"], Json::from("sedentary"));
        assert_eq!(fields["timestamp_16"], Json::from(27_492));
    }

    #[test]
    fn a_made_activity() {
        let t = TempDir::new("fit");
        let start = FIT_EPOCH + 1_000_000_000;
        let bytes = fit_writer::activity(7_001, start, 3, 150);
        let path = t.join("a.fit");
        fs::write(&path, bytes).unwrap();
        let parsed = parse_file(&path).unwrap();
        assert_eq!(parsed.file_id.serial, Some(7_001));
        assert_eq!(parsed.file_id.time_created, Some(start));
        assert_eq!(parsed.sessions.len(), 1);
        let session = &parsed.sessions[0];
        assert_eq!(session.start_time, start);
        assert_eq!(session.end_time, start + 3);
        assert_eq!(session.sport.as_deref(), Some("running"));
        assert_eq!(session.total_distance, Some(30.0));
        assert_eq!(session.total_calories, Some(12));
        assert_eq!(session.avg_heart_rate, Some(150));
        assert_eq!(parsed.samples.len(), 3);
        let sample = &parsed.samples[1];
        assert_eq!(sample.timestamp, start + 1);
        assert_eq!(sample.heart_rate, Some(151));
        assert_eq!(sample.distance, Some(10.0));
        assert_eq!(sample.speed, Some(10.0));
        assert!((sample.latitude.unwrap() - 45.0).abs() < 1e-6);
        assert!((sample.longitude.unwrap() - (-73.5)).abs() < 1e-6);
        // The messages: the file_id and the session.
        let kinds_seen: Vec<&str> = parsed.messages.iter().map(|m| m.kind.as_str()).collect();
        assert_eq!(kinds_seen, ["file_id", "session"]);
        assert_eq!(parsed.messages[0].timestamp, 0);
    }

    #[test]
    fn a_made_health_file() {
        let t = TempDir::new("health");
        let night = FIT_EPOCH + 1_100_000_000;
        let bytes = fit_writer::health(7_001, night);
        let path = t.join("h.fit");
        fs::write(&path, bytes).unwrap();
        let parsed = parse_file(&path).unwrap();
        // The stress message has its own time field.
        let stress = kinds(&parsed, "stress_level");
        assert_eq!(stress.len(), 2);
        assert_eq!(stress[0].timestamp, night + 180);
        let fields: Json = serde_json::from_str(&stress[0].fields).unwrap();
        assert_eq!(fields["stress_level_value"], Json::from(25));
        assert_eq!(fields["stress_level_time"], Json::from(night + 180));
        let spo2 = kinds(&parsed, "spo2_data");
        assert_eq!(spo2.len(), 1);
        let fields: Json = serde_json::from_str(&spo2[0].fields).unwrap();
        assert_eq!(fields["reading_spo2"], Json::from(96));
        assert_eq!(fields["mode"], Json::from("periodic"));
        let levels = kinds(&parsed, "sleep_level");
        assert_eq!(levels.len(), 3);
        let fields: Json = serde_json::from_str(&levels[2].fields).unwrap();
        assert_eq!(fields["sleep_level"], Json::from("rem"));
        // The monitoring messages: one full time, then the low 16 bits.
        let monitoring = kinds(&parsed, "monitoring");
        assert_eq!(monitoring.len(), 3);
        assert_eq!(monitoring[0].timestamp, night);
        assert_eq!(monitoring[1].timestamp, night + 120);
        assert_eq!(monitoring[2].timestamp, night + 240);
        let fields: Json = serde_json::from_str(&monitoring[2].fields).unwrap();
        assert_eq!(fields["heart_rate"], Json::from(52));
        // The same data in two files has the same digest.
        let again =
            parse_records(&fitparser::from_bytes(&fit_writer::health(7_001, night)).unwrap());
        assert_eq!(again.messages[3].digest, parsed.messages[3].digest);
        assert_ne!(parsed.messages[3].digest, parsed.messages[4].digest);
    }

    #[test]
    fn the_time_of_the_low_16_bits() {
        let t = TempDir::new("ts16");
        let start = FIT_EPOCH + 2_000_000;
        // The 16 bits wrap between the full time and the message: the time
        // goes forward across the wrap.
        let low = ((start - FIT_EPOCH + 70_000) & 0xFFFF) as u16;
        let bytes = fit_writer::fit_file(&[
            fit_writer::file_id(1, start),
            fit_writer::monitoring(start, 60),
            fit_writer::monitoring_16(low, 61),
        ]);
        fs::write(t.join("w.fit"), bytes).unwrap();
        let parsed = parse_file(&t.join("w.fit")).unwrap();
        let monitoring = kinds(&parsed, "monitoring");
        assert_eq!(monitoring[1].timestamp, start + 70_000 - 65_536);
    }

    #[test]
    fn not_a_fit_file() {
        let t = TempDir::new("notfit");
        fs::write(t.join("x.fit"), b"hello").unwrap();
        assert!(parse_file(&t.join("x.fit")).is_err());
    }
}
