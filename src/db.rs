//! The database: the files that were processed, the activities, the samples
//! and all the other messages, with views on the data of the health of the
//! wearer. Times are Unix seconds, distances m, speeds m/s.

use std::path::Path;

use rusqlite::{named_params, params, Connection, OptionalExtension};

use crate::fit::{FileId, Parsed};

/// The version of the schema, in `PRAGMA user_version`. 2: the table
/// messages; a database of before decodes its files again.
const VERSION: i64 = 2;

pub struct Db {
    conn: Connection,
}

/// A file that was processed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub id: i64,
    pub size: u64,
    pub mtime: i64,
    pub sha256: String,
    pub error: Option<String>,
}

/// What `store` added.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stored {
    pub activities_new: u64,
    pub activities_updated: u64,
    pub samples_new: u64,
    pub messages_new: u64,
}

impl std::ops::AddAssign for Stored {
    fn add_assign(&mut self, other: Stored) {
        self.activities_new += other.activities_new;
        self.activities_updated += other.activities_updated;
        self.samples_new += other.samples_new;
        self.messages_new += other.messages_new;
    }
}

/// The numbers of rows of the tables.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub files: u64,
    pub activities: u64,
    pub samples: u64,
    pub messages: u64,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS files (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  size INTEGER NOT NULL,
  mtime INTEGER NOT NULL,
  sha256 TEXT NOT NULL,
  file_type TEXT,
  manufacturer TEXT,
  product TEXT,
  serial INTEGER,
  time_created INTEGER,
  processed_at INTEGER NOT NULL,
  error TEXT
);
CREATE INDEX IF NOT EXISTS files_sha256 ON files (sha256);
CREATE TABLE IF NOT EXISTS activities (
  id INTEGER PRIMARY KEY,
  serial INTEGER NOT NULL,
  start_time INTEGER NOT NULL,
  end_time INTEGER NOT NULL,
  file_id INTEGER NOT NULL REFERENCES files (id),
  sport TEXT,
  sub_sport TEXT,
  total_elapsed_time REAL,
  total_timer_time REAL,
  total_distance REAL,
  total_calories INTEGER,
  total_ascent INTEGER,
  total_descent INTEGER,
  avg_speed REAL,
  max_speed REAL,
  avg_heart_rate INTEGER,
  max_heart_rate INTEGER,
  avg_cadence INTEGER,
  max_cadence INTEGER,
  avg_power INTEGER,
  max_power INTEGER,
  normalized_power INTEGER,
  extra TEXT,
  UNIQUE (serial, start_time)
);
CREATE TABLE IF NOT EXISTS samples (
  serial INTEGER NOT NULL,
  timestamp INTEGER NOT NULL,
  activity_id INTEGER REFERENCES activities (id),
  latitude REAL,
  longitude REAL,
  distance REAL,
  altitude REAL,
  speed REAL,
  heart_rate INTEGER,
  cadence INTEGER,
  power INTEGER,
  temperature INTEGER,
  extra TEXT,
  PRIMARY KEY (serial, timestamp)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS samples_activity ON samples (activity_id, timestamp);
-- Every message of every file but the records: the name of the message in
-- the profile (or its number), its time (0 without one), and its fields as
-- a JSON object. The same data in two files is one row.
CREATE TABLE IF NOT EXISTS messages (
  serial INTEGER NOT NULL,
  kind TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  digest BLOB NOT NULL,
  file_id INTEGER NOT NULL REFERENCES files (id),
  fields TEXT NOT NULL,
  PRIMARY KEY (serial, kind, timestamp, digest)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS messages_kind_time ON messages (kind, timestamp);
-- The health of the wearer, out of the messages.
CREATE VIEW IF NOT EXISTS stress AS
  SELECT serial, timestamp, json_extract(fields, '$.stress_level_value') AS level, file_id
  FROM messages WHERE kind = 'stress_level';
CREATE VIEW IF NOT EXISTS spo2 AS
  SELECT serial, timestamp, json_extract(fields, '$.reading_spo2') AS spo2,
    json_extract(fields, '$.reading_confidence') AS confidence,
    json_extract(fields, '$.mode') AS mode, file_id
  FROM messages WHERE kind = 'spo2_data';
CREATE VIEW IF NOT EXISTS respiration AS
  SELECT serial, timestamp, json_extract(fields, '$.respiration_rate') AS rate, file_id
  FROM messages WHERE kind = 'respiration_rate';
CREATE VIEW IF NOT EXISTS sleep_levels AS
  SELECT serial, timestamp, json_extract(fields, '$.sleep_level') AS level, file_id
  FROM messages WHERE kind = 'sleep_level';
CREATE VIEW IF NOT EXISTS sleep AS
  SELECT serial, timestamp,
    json_extract(fields, '$.overall_sleep_score') AS overall_score,
    json_extract(fields, '$.sleep_quality_score') AS quality_score,
    json_extract(fields, '$.sleep_recovery_score') AS recovery_score,
    json_extract(fields, '$.sleep_duration_score') AS duration_score,
    json_extract(fields, '$.deep_sleep_score') AS deep_score,
    json_extract(fields, '$.light_sleep_score') AS light_score,
    json_extract(fields, '$.rem_sleep_score') AS rem_score,
    json_extract(fields, '$.awake_time_score') AS awake_time_score,
    json_extract(fields, '$.awakenings_count_score') AS awakenings_count_score,
    json_extract(fields, '$.awakenings_count') AS awakenings_count,
    json_extract(fields, '$.combined_awake_score') AS combined_awake_score,
    json_extract(fields, '$.sleep_restlessness_score') AS restlessness_score,
    json_extract(fields, '$.interruptions_score') AS interruptions_score,
    json_extract(fields, '$.average_stress_during_sleep') AS average_stress,
    file_id
  FROM messages WHERE kind = 'sleep_assessment';
CREATE VIEW IF NOT EXISTS hrv AS
  SELECT serial, timestamp, json_extract(fields, '$.value') AS rmssd, file_id
  FROM messages WHERE kind = 'hrv_value';
CREATE VIEW IF NOT EXISTS hrv_status AS
  SELECT serial, timestamp,
    json_extract(fields, '$.weekly_average') AS weekly_average,
    json_extract(fields, '$.last_night_average') AS last_night_average,
    json_extract(fields, '$.last_night_5_min_high') AS last_night_5_min_high,
    json_extract(fields, '$.baseline_low_upper') AS baseline_low_upper,
    json_extract(fields, '$.baseline_balanced_lower') AS baseline_balanced_lower,
    json_extract(fields, '$.baseline_balanced_upper') AS baseline_balanced_upper,
    json_extract(fields, '$.status') AS status, file_id
  FROM messages WHERE kind = 'hrv_status_summary';
CREATE VIEW IF NOT EXISTS heart_rate AS
  SELECT serial, timestamp, json_extract(fields, '$.heart_rate') AS bpm, file_id
  FROM messages WHERE kind = 'monitoring' AND json_extract(fields, '$.heart_rate') IS NOT NULL;
CREATE VIEW IF NOT EXISTS steps AS
  SELECT serial, timestamp, json_extract(fields, '$.steps') AS steps,
    json_extract(fields, '$.activity_type') AS activity_type,
    json_extract(fields, '$.intensity') AS intensity,
    json_extract(fields, '$.active_calories') AS active_calories,
    json_extract(fields, '$.distance') AS distance,
    json_extract(fields, '$.duration_min') AS duration_min, file_id
  FROM messages WHERE kind = 'monitoring' AND json_extract(fields, '$.steps') IS NOT NULL;
CREATE VIEW IF NOT EXISTS resting_heart_rate AS
  SELECT serial, timestamp,
    json_extract(fields, '$.resting_heart_rate') AS resting_heart_rate,
    json_extract(fields, '$.current_day_resting_heart_rate') AS current_day_resting_heart_rate,
    file_id
  FROM messages WHERE kind = 'monitoring_hr_data';
CREATE VIEW IF NOT EXISTS body_battery AS
  SELECT serial, timestamp, json_extract(fields, '$.level') AS level,
    json_extract(fields, '$.charged') AS charged,
    json_extract(fields, '$.uncharged') AS uncharged, file_id
  FROM messages WHERE kind = 'hsa_body_battery_data';
CREATE VIEW IF NOT EXISTS skin_temperature AS
  SELECT serial, timestamp, json_extract(fields, '$.nightly_value') AS nightly_value,
    json_extract(fields, '$.average_deviation') AS average_deviation,
    json_extract(fields, '$.average_7_day_deviation') AS average_7_day_deviation, file_id
  FROM messages WHERE kind = 'skin_temp_overnight';
CREATE VIEW IF NOT EXISTS vo2max AS
  SELECT serial, timestamp, json_extract(fields, '$.vo2_max') AS vo2_max,
    json_extract(fields, '$.sport') AS sport,
    json_extract(fields, '$.sub_sport') AS sub_sport, file_id
  FROM messages WHERE kind = 'max_met_data';
";

const ACTIVITY_COLUMNS: &str = "sport, sub_sport, total_elapsed_time, total_timer_time, \
total_distance, total_calories, total_ascent, total_descent, avg_speed, max_speed, \
avg_heart_rate, max_heart_rate, avg_cadence, max_cadence, avg_power, max_power, \
normalized_power, extra";

impl Db {
    /// Opens the database (made with its tables when it does not exist).
    pub fn open(path: &Path) -> rusqlite::Result<Db> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
        )?;
        let db = Db { conn };
        db.prepare_schema()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn in_memory() -> rusqlite::Result<Db> {
        let db = Db {
            conn: Connection::open_in_memory()?,
        };
        db.prepare_schema()?;
        Ok(db)
    }

    /// The tables and the views; a database of a version before gets its
    /// files decoded again (the rows lose their size and hash).
    fn prepare_schema(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(SCHEMA)?;
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < VERSION {
            let again = self
                .conn
                .execute("UPDATE files SET size = -1, sha256 = ''", [])?;
            if again > 0 {
                log!("the database is of version {version}: its {again} files are decoded again");
            }
            self.conn
                .execute_batch(&format!("PRAGMA user_version = {VERSION}"))?;
        }
        Ok(())
    }

    pub fn file(&self, path: &str) -> rusqlite::Result<Option<FileRow>> {
        self.conn
            .query_row(
                "SELECT id, size, mtime, sha256, error FROM files WHERE path = ?1",
                [path],
                |row| {
                    Ok(FileRow {
                        id: row.get(0)?,
                        size: row.get::<_, i64>(1)?.try_into().unwrap_or(u64::MAX),
                        mtime: row.get(2)?,
                        sha256: row.get(3)?,
                        error: row.get(4)?,
                    })
                },
            )
            .optional()
    }

    /// Whether a file with this content was decoded without an error.
    pub fn content_parsed(&self, sha256: &str) -> rusqlite::Result<bool> {
        self.conn
            .query_row(
                "SELECT 1 FROM files WHERE sha256 = ?1 AND error IS NULL LIMIT 1",
                [sha256],
                |_| Ok(()),
            )
            .optional()
            .map(|found| found.is_some())
    }

    /// Writes the row of a file (the row of the path, when there is one).
    /// Gives its id.
    pub fn record_file(
        &self,
        path: &str,
        size: u64,
        mtime: i64,
        sha256: &str,
        file_id: Option<&FileId>,
        error: Option<&str>,
    ) -> rusqlite::Result<i64> {
        let empty = FileId::default();
        let id = file_id.unwrap_or(&empty);
        self.conn.execute(
            "INSERT INTO files (path, size, mtime, sha256, file_type, manufacturer, product, \
             serial, time_created, processed_at, error) \
             VALUES (:path, :size, :mtime, :sha256, :file_type, :manufacturer, :product, \
             :serial, :time_created, unixepoch(), :error) \
             ON CONFLICT (path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime, \
             sha256 = excluded.sha256, file_type = excluded.file_type, \
             manufacturer = excluded.manufacturer, product = excluded.product, \
             serial = excluded.serial, time_created = excluded.time_created, \
             processed_at = excluded.processed_at, error = excluded.error",
            named_params! {
                ":path": path,
                ":size": size as i64,
                ":mtime": mtime,
                ":sha256": sha256,
                ":file_type": id.file_type,
                ":manufacturer": id.manufacturer,
                ":product": id.product,
                ":serial": id.serial.map(i64::from),
                ":time_created": id.time_created,
                ":error": error,
            },
        )?;
        self.conn
            .query_row("SELECT id FROM files WHERE path = ?1", [path], |row| {
                row.get(0)
            })
    }

    /// Stores the data of a decoded file: an activity with the start time of
    /// a known one is updated; a sample with the time of a known one, and a
    /// message with the time and the content of a known one, are left (the
    /// data of a moment is stored once).
    pub fn store(&mut self, file: i64, serial: i64, parsed: &Parsed) -> rusqlite::Result<Stored> {
        let tx = self.conn.transaction()?;
        let mut stored = Stored::default();
        let mut activities: Vec<(i64, i64, i64)> = Vec::new();
        for session in &parsed.sessions {
            let known: Option<i64> = tx
                .query_row(
                    "SELECT id FROM activities WHERE serial = ?1 AND start_time = ?2",
                    params![serial, session.start_time],
                    |row| row.get(0),
                )
                .optional()?;
            let values = named_params! {
                ":serial": serial,
                ":start_time": session.start_time,
                ":end_time": session.end_time,
                ":file_id": file,
                ":sport": session.sport,
                ":sub_sport": session.sub_sport,
                ":total_elapsed_time": session.total_elapsed_time,
                ":total_timer_time": session.total_timer_time,
                ":total_distance": session.total_distance,
                ":total_calories": session.total_calories,
                ":total_ascent": session.total_ascent,
                ":total_descent": session.total_descent,
                ":avg_speed": session.avg_speed,
                ":max_speed": session.max_speed,
                ":avg_heart_rate": session.avg_heart_rate,
                ":max_heart_rate": session.max_heart_rate,
                ":avg_cadence": session.avg_cadence,
                ":max_cadence": session.max_cadence,
                ":avg_power": session.avg_power,
                ":max_power": session.max_power,
                ":normalized_power": session.normalized_power,
                ":extra": session.extra,
            };
            let id = match known {
                Some(id) => {
                    let assignments: Vec<String> = ["end_time", "file_id"]
                        .into_iter()
                        .chain(ACTIVITY_COLUMNS.split(", "))
                        .map(|column| format!("{column} = :{column}"))
                        .collect();
                    tx.execute(
                        &format!(
                            "UPDATE activities SET {} WHERE serial = :serial AND start_time = :start_time",
                            assignments.join(", ")
                        ),
                        values,
                    )?;
                    stored.activities_updated += 1;
                    id
                }
                None => {
                    let placeholders: Vec<String> = ACTIVITY_COLUMNS
                        .split(", ")
                        .map(|column| format!(":{column}"))
                        .collect();
                    tx.execute(
                        &format!(
                            "INSERT INTO activities (serial, start_time, end_time, file_id, {ACTIVITY_COLUMNS}) \
                             VALUES (:serial, :start_time, :end_time, :file_id, {})",
                            placeholders.join(", ")
                        ),
                        values,
                    )?;
                    stored.activities_new += 1;
                    tx.last_insert_rowid()
                }
            };
            activities.push((session.start_time, session.end_time, id));
        }
        {
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO samples (serial, timestamp, activity_id, latitude, \
                 longitude, distance, altitude, speed, heart_rate, cadence, power, temperature, \
                 extra) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?;
            for sample in &parsed.samples {
                let changed = insert.execute(params![
                    serial,
                    sample.timestamp,
                    activity_of(&activities, sample.timestamp),
                    sample.latitude,
                    sample.longitude,
                    sample.distance,
                    sample.altitude,
                    sample.speed,
                    sample.heart_rate,
                    sample.cadence,
                    sample.power,
                    sample.temperature,
                    sample.extra,
                ])?;
                stored.samples_new += changed as u64;
            }
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO messages (serial, kind, timestamp, digest, file_id, fields) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for message in &parsed.messages {
                let changed = insert.execute(params![
                    serial,
                    message.kind,
                    message.timestamp,
                    &message.digest[..],
                    file,
                    message.fields,
                ])?;
                stored.messages_new += changed as u64;
            }
        }
        tx.commit()?;
        Ok(stored)
    }

    pub fn totals(&self) -> rusqlite::Result<Totals> {
        let count = |table: &str| -> rusqlite::Result<u64> {
            self.conn
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get::<_, i64>(0)
                })
                .map(|n| n as u64)
        };
        Ok(Totals {
            files: count("files")?,
            activities: count("activities")?,
            samples: count("samples")?,
            messages: count("messages")?,
        })
    }

    #[cfg(test)]
    pub fn query_i64(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[cfg(test)]
    pub fn query_text(&self, sql: &str) -> String {
        self.conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[cfg(test)]
    pub fn set_version(&self, version: i64) {
        self.conn
            .execute_batch(&format!("PRAGMA user_version = {version}"))
            .unwrap();
    }
}

/// The activity of a sample: the one whose time covers it, else the only
/// one of the file.
fn activity_of(activities: &[(i64, i64, i64)], timestamp: i64) -> Option<i64> {
    activities
        .iter()
        .find(|(start, end, _)| *start <= timestamp && timestamp <= *end)
        .map(|(_, _, id)| *id)
        .or(match activities {
            [(_, _, id)] => Some(*id),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::{self, Message, Sample, Session};
    use crate::fit_writer::{self, FIT_EPOCH};
    use crate::testutil::TempDir;

    fn session(start: i64, seconds: i64) -> Session {
        Session {
            start_time: start,
            end_time: start + seconds,
            sport: Some("running".into()),
            sub_sport: None,
            total_elapsed_time: Some(seconds as f64),
            total_timer_time: Some(seconds as f64),
            total_distance: Some(10.0 * seconds as f64),
            total_calories: Some(4 * seconds),
            total_ascent: None,
            total_descent: None,
            avg_speed: Some(10.0),
            max_speed: None,
            avg_heart_rate: Some(150),
            max_heart_rate: None,
            avg_cadence: None,
            max_cadence: None,
            avg_power: None,
            max_power: None,
            normalized_power: None,
            extra: None,
        }
    }

    fn sample(timestamp: i64, heart_rate: i64) -> Sample {
        Sample {
            timestamp,
            latitude: Some(45.0),
            longitude: Some(-73.5),
            distance: None,
            altitude: None,
            speed: Some(10.0),
            heart_rate: Some(heart_rate),
            cadence: None,
            power: None,
            temperature: None,
            extra: None,
        }
    }

    fn message(kind: &str, timestamp: i64, fields: &str) -> Message {
        let mut digest = [0u8; 16];
        digest[..8].copy_from_slice(&(fields.len() as u64).to_le_bytes());
        digest[8..].copy_from_slice(&timestamp.to_le_bytes());
        Message {
            kind: kind.to_string(),
            timestamp,
            fields: fields.to_string(),
            digest,
        }
    }

    #[test]
    fn the_data_of_a_moment_is_stored_once() {
        let mut db = Db::in_memory().unwrap();
        let file = db
            .record_file("GARMIN/Activity/a.fit", 10, 1, "aa", None, None)
            .unwrap();
        let parsed = Parsed {
            file_id: FileId::default(),
            sessions: vec![session(1_000, 3)],
            samples: vec![sample(1_000, 150), sample(1_001, 151), sample(1_002, 152)],
            messages: vec![
                message("file_id", 0, r#"{"type":"activity"}"#),
                message("session", 1_003, r#"{"sport":"running"}"#),
            ],
        };
        let stored = db.store(file, 7, &parsed).unwrap();
        assert_eq!(
            stored,
            Stored {
                activities_new: 1,
                activities_updated: 0,
                samples_new: 3,
                messages_new: 2,
            }
        );
        assert_eq!(
            db.query_i64("SELECT count(*) FROM samples WHERE activity_id = 1"),
            3
        );

        // The same activity in an other file, saved again with one more
        // second: the activity is updated in place, one sample is new, the
        // file_id message is the same data, the session message is other.
        let other = db
            .record_file("GARMIN/Activity/b.fit", 11, 2, "bb", None, None)
            .unwrap();
        let parsed = Parsed {
            file_id: FileId::default(),
            sessions: vec![session(1_000, 4)],
            samples: vec![sample(1_000, 150), sample(1_003, 153)],
            messages: vec![
                message("file_id", 0, r#"{"type":"activity"}"#),
                message("session", 1_004, r#"{"sport":"running"}"#),
            ],
        };
        let stored = db.store(other, 7, &parsed).unwrap();
        assert_eq!(
            stored,
            Stored {
                activities_new: 0,
                activities_updated: 1,
                samples_new: 1,
                messages_new: 1,
            }
        );
        assert_eq!(
            db.totals().unwrap(),
            Totals {
                files: 2,
                activities: 1,
                samples: 4,
                messages: 3
            }
        );
        assert_eq!(db.query_i64("SELECT end_time FROM activities"), 1_004);
        assert_eq!(db.query_i64("SELECT file_id FROM activities"), other);
        assert_eq!(
            db.query_i64("SELECT heart_rate FROM samples WHERE timestamp = 1000"),
            150
        );

        // An other device at the same moments: other data.
        let stored = db.store(other, 8, &parsed).unwrap();
        assert_eq!(stored.activities_new, 1);
        assert_eq!(stored.samples_new, 2);
        assert_eq!(stored.messages_new, 2);
    }

    #[test]
    fn the_views_read_the_health_messages() {
        let mut db = Db::in_memory().unwrap();
        let file = db
            .record_file("GARMIN/Monitor/M1.FIT", 10, 1, "aa", None, None)
            .unwrap();
        let night = FIT_EPOCH + 1_100_000_000;
        let records = fitparser::from_bytes(&fit_writer::health(7_001, night)).unwrap();
        let parsed = fit::parse_records(&records);
        let stored = db.store(file, 7_001, &parsed).unwrap();
        assert_eq!(stored.messages_new, 10);

        assert_eq!(db.query_i64("SELECT count(*) FROM stress"), 2);
        assert_eq!(
            db.query_i64(&format!(
                "SELECT level FROM stress WHERE timestamp = {}",
                night + 360
            )),
            30
        );
        assert_eq!(db.query_i64("SELECT spo2 FROM spo2"), 96);
        assert_eq!(db.query_i64("SELECT confidence FROM spo2"), 80);
        assert_eq!(db.query_text("SELECT mode FROM spo2"), "periodic");
        assert_eq!(db.query_i64("SELECT count(*) FROM sleep_levels"), 3);
        assert_eq!(
            db.query_text(&format!(
                "SELECT level FROM sleep_levels WHERE timestamp = {}",
                night + 1_200
            )),
            "rem"
        );
        // The heart rate of the monitoring messages, at their full time.
        assert_eq!(db.query_i64("SELECT count(*) FROM heart_rate"), 3);
        assert_eq!(
            db.query_i64(&format!(
                "SELECT bpm FROM heart_rate WHERE timestamp = {}",
                night + 240
            )),
            52
        );
        assert_eq!(db.query_i64("SELECT count(*) FROM steps"), 0);
        assert_eq!(db.query_i64("SELECT count(*) FROM sleep"), 0);
        assert_eq!(db.query_i64("SELECT count(*) FROM hrv"), 0);
        assert_eq!(db.query_i64("SELECT count(*) FROM body_battery"), 0);

        // The same night from an other file (the watch rewrote it): nothing new.
        let again = db
            .record_file("GARMIN/Monitor/M2.FIT", 10, 2, "bb", None, None)
            .unwrap();
        assert_eq!(db.store(again, 7_001, &parsed).unwrap().messages_new, 0);
    }

    #[test]
    fn a_file_row_is_one_per_path() {
        let db = Db::in_memory().unwrap();
        let id = db
            .record_file("x.fit", 1, 1, "aa", None, Some("not FIT"))
            .unwrap();
        assert_eq!(
            db.file("x.fit").unwrap().unwrap().error.as_deref(),
            Some("not FIT")
        );
        assert!(!db.content_parsed("aa").unwrap());
        let file_id = FileId {
            file_type: Some("activity".into()),
            serial: Some(5),
            ..FileId::default()
        };
        let again = db
            .record_file("x.fit", 2, 2, "bb", Some(&file_id), None)
            .unwrap();
        assert_eq!(again, id);
        let row = db.file("x.fit").unwrap().unwrap();
        assert_eq!(
            (row.size, row.mtime, row.sha256.as_str(), row.error),
            (2, 2, "bb", None)
        );
        assert!(db.content_parsed("bb").unwrap());
        assert_eq!(db.query_i64("SELECT serial FROM files"), 5);
        assert_eq!(db.file("y.fit").unwrap(), None);
    }

    #[test]
    fn a_database_of_before_decodes_its_files_again() {
        let t = TempDir::new("version");
        let path = t.join("garmin.sqlite");
        {
            let db = Db::open(&path).unwrap();
            db.record_file("x.fit", 10, 1, "aa", None, None).unwrap();
            db.set_version(0);
        }
        let db = Db::open(&path).unwrap();
        let row = db.file("x.fit").unwrap().unwrap();
        assert_eq!(row.size, u64::MAX);
        assert_eq!(row.sha256, "");
        assert!(!db.content_parsed("aa").unwrap());
        assert_eq!(db.query_i64("PRAGMA user_version"), VERSION);
        // Opened again: nothing changes.
        db.record_file("x.fit", 10, 1, "aa", None, None).unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.file("x.fit").unwrap().unwrap().size, 10);
    }

    #[test]
    fn the_activity_of_a_sample() {
        let activities = [(100, 200, 1), (300, 400, 2)];
        assert_eq!(activity_of(&activities, 150), Some(1));
        assert_eq!(activity_of(&activities, 400), Some(2));
        assert_eq!(activity_of(&activities, 250), None);
        assert_eq!(activity_of(&activities[..1], 250), Some(1));
        assert_eq!(activity_of(&[], 250), None);
    }
}
