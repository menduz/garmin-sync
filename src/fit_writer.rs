//! A writer of FIT files for the tests: a header, a definition and a data
//! message for each message, the CRC of the header and the data. The
//! numbers of the messages and of the fields are those of the Garmin
//! profile.

pub use crate::fit::FIT_EPOCH;

pub const FILE_ID: u16 = 0;
pub const SESSION: u16 = 18;
pub const RECORD: u16 = 20;
pub const MONITORING: u16 = 55;
pub const STRESS_LEVEL: u16 = 227;
pub const SPO2_DATA: u16 = 269;
pub const SLEEP_LEVEL: u16 = 275;

struct Field {
    number: u8,
    base_type: u8,
    bytes: Vec<u8>,
}

pub struct Message {
    global: u16,
    fields: Vec<Field>,
}

impl Message {
    pub fn new(global: u16) -> Message {
        Message {
            global,
            fields: Vec::new(),
        }
    }

    fn field(mut self, number: u8, base_type: u8, bytes: Vec<u8>) -> Message {
        self.fields.push(Field {
            number,
            base_type,
            bytes,
        });
        self
    }

    pub fn enum8(self, number: u8, value: u8) -> Message {
        self.field(number, 0x00, vec![value])
    }

    pub fn u8(self, number: u8, value: u8) -> Message {
        self.field(number, 0x02, vec![value])
    }

    pub fn s16(self, number: u8, value: i16) -> Message {
        self.field(number, 0x83, value.to_le_bytes().to_vec())
    }

    pub fn u16(self, number: u8, value: u16) -> Message {
        self.field(number, 0x84, value.to_le_bytes().to_vec())
    }

    pub fn s32(self, number: u8, value: i32) -> Message {
        self.field(number, 0x85, value.to_le_bytes().to_vec())
    }

    pub fn u32(self, number: u8, value: u32) -> Message {
        self.field(number, 0x86, value.to_le_bytes().to_vec())
    }

    pub fn u32z(self, number: u8, value: u32) -> Message {
        self.field(number, 0x8C, value.to_le_bytes().to_vec())
    }

    /// A date_time field: seconds since the epoch of FIT.
    pub fn timestamp(self, number: u8, unix: i64) -> Message {
        self.u32(number, (unix - FIT_EPOCH) as u32)
    }
}

/// The bytes of a file with these messages, each with its definition
/// (local message type 0).
pub fn fit_file(messages: &[Message]) -> Vec<u8> {
    let mut data = Vec::new();
    for message in messages {
        data.extend([0x40, 0, 0]);
        data.extend(message.global.to_le_bytes());
        data.push(message.fields.len() as u8);
        for field in &message.fields {
            data.extend([field.number, field.bytes.len() as u8, field.base_type]);
        }
        data.push(0x00);
        for field in &message.fields {
            data.extend(&field.bytes);
        }
    }
    let mut out = vec![14, 0x20];
    out.extend(2132u16.to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(b".FIT");
    // The CRC of the header: 0, "not computed".
    out.extend(0u16.to_le_bytes());
    out.extend(&data);
    // The CRC of the file covers the header and the data.
    out.extend(crc(&out).to_le_bytes());
    out
}

const CRC_TABLE: [u16; 16] = [
    0x0000, 0xCC01, 0xD801, 0x1400, 0xF001, 0x3C00, 0x2800, 0xE401, 0xA001, 0x6C00, 0x7800, 0xB401,
    0x5000, 0x9C01, 0x8801, 0x4400,
];

pub fn crc(bytes: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for byte in bytes {
        for nibble in [byte & 0x0F, byte >> 4] {
            let tmp = CRC_TABLE[(crc & 0x0F) as usize];
            crc = (crc >> 4) & 0x0FFF;
            crc ^= tmp ^ CRC_TABLE[nibble as usize];
        }
    }
    crc
}

pub fn semicircles(degrees: f64) -> i32 {
    (degrees / 180.0 * 2_147_483_648.0) as i32
}

/// file_id: an activity of a Garmin with this serial, created at `created`.
pub fn file_id(serial: u32, created: i64) -> Message {
    file_id_of_type(serial, created, 4)
}

/// file_id of a file of this type (4 activity, 32 monitoring_b).
pub fn file_id_of_type(serial: u32, created: i64, file_type: u8) -> Message {
    Message::new(FILE_ID)
        .enum8(0, file_type)
        .u16(1, 1)
        .u16(2, 2697)
        .u32z(3, serial)
        .timestamp(4, created)
}

/// A record at `timestamp`, at 45 N 73.5 W, with this heart rate, `distance`
/// m from the start at 10 m/s.
pub fn record(timestamp: i64, heart_rate: u8, distance: f64) -> Message {
    Message::new(RECORD)
        .timestamp(253, timestamp)
        .s32(0, semicircles(45.0))
        .s32(1, semicircles(-73.5))
        .u8(3, heart_rate)
        .u32(5, (distance * 100.0) as u32)
        .u16(6, 10_000)
}

/// A session of running from `start` for `seconds`, 10 m each second, 4 kcal
/// each second, with this average heart rate.
pub fn session(start: i64, seconds: i64, avg_heart_rate: u8) -> Message {
    Message::new(SESSION)
        .timestamp(253, start + seconds)
        .timestamp(2, start)
        .enum8(5, 1)
        .u32(7, (seconds * 1000) as u32)
        .u32(8, (seconds * 1000) as u32)
        .u32(9, (seconds * 10 * 100) as u32)
        .u16(11, (seconds * 4) as u16)
        .u8(16, avg_heart_rate)
}

/// A monitoring message with a full time and a heart rate.
pub fn monitoring(timestamp: i64, heart_rate: u8) -> Message {
    Message::new(MONITORING)
        .timestamp(253, timestamp)
        .u8(27, heart_rate)
}

/// A monitoring message with only the low 16 bits of its time.
pub fn monitoring_16(low: u16, heart_rate: u8) -> Message {
    Message::new(MONITORING).u16(26, low).u8(27, heart_rate)
}

/// A stress level at `time` (the field stress_level_time).
pub fn stress(time: i64, level: i16) -> Message {
    Message::new(STRESS_LEVEL).s16(0, level).timestamp(1, time)
}

/// A periodic SpO2 reading.
pub fn spo2(timestamp: i64, spo2: u8, confidence: u8) -> Message {
    Message::new(SPO2_DATA)
        .timestamp(253, timestamp)
        .u8(0, spo2)
        .u8(1, confidence)
        .enum8(2, 3)
}

/// A sleep level (1 awake, 2 light, 3 deep, 4 rem).
pub fn sleep_level(timestamp: i64, level: u8) -> Message {
    Message::new(SLEEP_LEVEL)
        .timestamp(253, timestamp)
        .enum8(0, level)
}

/// A whole activity file: a run of `seconds` from `start`, one record each
/// second with the heart rate `avg_heart_rate + i`.
pub fn activity(serial: u32, start: i64, seconds: i64, avg_heart_rate: u8) -> Vec<u8> {
    let mut messages = vec![file_id(serial, start)];
    for i in 0..seconds {
        messages.push(record(start + i, avg_heart_rate + i as u8, 10.0 * i as f64));
    }
    messages.push(session(start, seconds, avg_heart_rate));
    fit_file(&messages)
}

/// A health file of a night from `night`: three monitoring messages (a
/// full time, then the low 16 bits, 2 min apart), two stress levels, one
/// SpO2 reading and three sleep levels.
pub fn health(serial: u32, night: i64) -> Vec<u8> {
    let low = |seconds: i64| ((night + seconds - FIT_EPOCH) & 0xFFFF) as u16;
    fit_file(&[
        file_id_of_type(serial, night, 32),
        monitoring(night, 50),
        monitoring_16(low(120), 51),
        monitoring_16(low(240), 52),
        stress(night + 180, 25),
        stress(night + 360, 30),
        spo2(night + 300, 96, 80),
        sleep_level(night, 2),
        sleep_level(night + 600, 3),
        sleep_level(night + 1_200, 4),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crc_of_nothing_and_of_a_byte() {
        assert_eq!(crc(&[]), 0);
        // The table entry of the low nibble, then of the high nibble.
        assert_eq!(crc(&[0x01]), 0xC0C1);
    }
}
