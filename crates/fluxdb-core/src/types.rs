use std::collections::BTreeMap;
use std::fmt;
use serde::{Deserialize, Serialize};

// ── Timestamp ─────────────────────────────────────────────────────────────────

/// Nanoseconds since the Unix epoch (i64 to allow negative values for pre-1970 data).
pub type Timestamp = i64;

/// Helper constants for timestamp arithmetic.
pub mod ts {
    use super::Timestamp;

    pub const NANOS_PER_MICRO: Timestamp  = 1_000;
    pub const NANOS_PER_MILLI: Timestamp  = 1_000_000;
    pub const NANOS_PER_SEC:   Timestamp  = 1_000_000_000;
    pub const NANOS_PER_MIN:   Timestamp  = 60  * NANOS_PER_SEC;
    pub const NANOS_PER_HOUR:  Timestamp  = 60  * NANOS_PER_MIN;
    pub const NANOS_PER_DAY:   Timestamp  = 24  * NANOS_PER_HOUR;

    /// Current wall-clock time as nanoseconds since Unix epoch.
    pub fn now() -> Timestamp {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before Unix epoch")
            .as_nanos() as Timestamp
    }
}

// ── Value ─────────────────────────────────────────────────────────────────────

/// The scalar types a field value can hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Float(f64),
    Integer(i64),
    Boolean(bool),
    /// UTF-8 string; stored inline in the data block.
    Text(String),
}

impl Value {
    /// Returns the discriminant name, used in type-mismatch error messages.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Float(_)   => "float",
            Value::Integer(_) => "integer",
            Value::Boolean(_) => "boolean",
            Value::Text(_)    => "text",
        }
    }

    /// Coerce to f64 for aggregation (bool → 0/1, integer → cast).
    pub fn to_f64(&self) -> Option<f64> {
        match self {
            Value::Float(v)   => Some(*v),
            Value::Integer(v) => Some(*v as f64),
            Value::Boolean(v) => Some(if *v { 1.0 } else { 0.0 }),
            Value::Text(_)    => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Float(v)   => write!(f, "{v}"),
            Value::Integer(v) => write!(f, "{v}i"),
            Value::Boolean(v) => write!(f, "{v}"),
            Value::Text(v)    => write!(f, "\"{v}\""),
        }
    }
}

impl From<f64>   for Value { fn from(v: f64)   -> Self { Value::Float(v)   } }
impl From<f32>   for Value { fn from(v: f32)   -> Self { Value::Float(v as f64) } }
impl From<i64>   for Value { fn from(v: i64)   -> Self { Value::Integer(v) } }
impl From<i32>   for Value { fn from(v: i32)   -> Self { Value::Integer(v as i64) } }
impl From<bool>  for Value { fn from(v: bool)  -> Self { Value::Boolean(v) } }
impl From<String> for Value { fn from(v: String) -> Self { Value::Text(v) } }
impl From<&str>  for Value { fn from(v: &str)  -> Self { Value::Text(v.to_owned()) } }

// ── Tags ──────────────────────────────────────────────────────────────────────

/// Ordered map of tag key → tag value (e.g. `{"host": "web1", "region": "us-east"}`).
/// BTreeMap keeps tags in deterministic order for consistent series-name generation.
pub type Tags = BTreeMap<String, String>;

// ── DataPoint ─────────────────────────────────────────────────────────────────

/// A single measurement: one (timestamp, field_name, value) triple inside a series.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataPoint {
    /// Nanoseconds since Unix epoch.
    pub timestamp: Timestamp,
    /// Field name (e.g. `"value"`, `"cpu_usage"`, `"price_close"`).
    pub field: String,
    /// The measured value.
    pub value: Value,
}

impl DataPoint {
    pub fn new(timestamp: Timestamp, field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self { timestamp, field: field.into(), value: value.into() }
    }
}

// ── SeriesKey ─────────────────────────────────────────────────────────────────

/// Uniquely identifies a series within the database.
///
/// Canonical string form (used as storage key):
///   `<measurement>[,<tag_key>=<tag_val>...][#<field>]`
///
/// Example: `"cpu,host=web1,region=us-east"`
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SeriesKey {
    pub measurement: String,
    pub tags: Tags,
}

impl SeriesKey {
    pub fn new(measurement: impl Into<String>) -> Self {
        Self { measurement: measurement.into(), tags: BTreeMap::new() }
    }

    pub fn with_tag(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.tags.insert(key.into(), value.into());
        self
    }

    /// Canonical string representation used as the on-disk series name.
    pub fn to_string_key(&self) -> String {
        if self.tags.is_empty() {
            return self.measurement.clone();
        }
        let tags: String = self.tags
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{},{tags}", self.measurement)
    }

    /// Parse from the canonical string form (infallible — unknown formats become a bare measurement).
    pub fn parse(s: &str) -> Self {
        let mut parts = s.splitn(2, ',');
        let measurement = parts.next().unwrap_or("").to_owned();
        let mut tags = BTreeMap::new();
        if let Some(tag_str) = parts.next() {
            for pair in tag_str.split(',') {
                if let Some((k, v)) = pair.split_once('=') {
                    tags.insert(k.to_owned(), v.to_owned());
                }
            }
        }
        Self { measurement, tags }
    }
}

impl std::str::FromStr for SeriesKey {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(SeriesKey::parse(s))
    }
}

impl fmt::Display for SeriesKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_string_key())
    }
}

// ── WriteEntry ────────────────────────────────────────────────────────────────

/// One logical write request: a set of field values for a series at a given timestamp.
///
/// A single line-protocol line like:
///   `cpu,host=web1 usage=0.82,idle=0.18 1700000000000000000`
/// becomes one `WriteEntry` with two fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteEntry {
    pub series: SeriesKey,
    pub timestamp: Timestamp,
    /// Field name → value map; at least one field is required.
    pub fields: BTreeMap<String, Value>,
}

impl WriteEntry {
    pub fn new(series: SeriesKey, timestamp: Timestamp) -> Self {
        Self { series, timestamp, fields: BTreeMap::new() }
    }

    pub fn with_field(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.fields.insert(name.into(), value.into());
        self
    }
}

// ── QueryResult ───────────────────────────────────────────────────────────────

/// A row returned from a query: (timestamp, optional tag values, field values).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    pub timestamp: Timestamp,
    /// Tag columns included in the result (populated by GROUP BY).
    pub tags: Tags,
    /// Field name → value for this row.
    pub fields: BTreeMap<String, Value>,
}

/// The result of a single series scan or aggregate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesResult {
    pub series: SeriesKey,
    /// Ordered column names (first column is always `"time"`).
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
}

/// Top-level query response, possibly spanning multiple series.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResult {
    pub results: Vec<SeriesResult>,
}

// ── TimeRange ─────────────────────────────────────────────────────────────────

/// A half-open interval `[start, end)` in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    pub start: Timestamp,
    pub end: Timestamp,
}

impl TimeRange {
    pub fn new(start: Timestamp, end: Timestamp) -> Self {
        debug_assert!(start <= end, "TimeRange: start must be <= end");
        Self { start, end }
    }

    pub fn contains(&self, ts: Timestamp) -> bool {
        ts >= self.start && ts < self.end
    }

    pub fn overlaps(&self, other: &TimeRange) -> bool {
        self.start < other.end && other.start < self.end
    }

    /// Duration in nanoseconds.
    pub fn duration_ns(&self) -> i64 {
        self.end - self.start
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_key_round_trip() {
        let key = SeriesKey::new("cpu")
            .with_tag("host", "web1")
            .with_tag("region", "us-east");
        let s = key.to_string_key();
        assert_eq!(s, "cpu,host=web1,region=us-east");
        let parsed = SeriesKey::parse(&s);
        assert_eq!(parsed, key);
    }

    #[test]
    fn series_key_no_tags() {
        let key = SeriesKey::new("temperature");
        assert_eq!(key.to_string_key(), "temperature");
        assert_eq!(SeriesKey::parse("temperature"), key);
    }

    #[test]
    fn value_to_f64() {
        assert_eq!(Value::Float(core::f64::consts::PI).to_f64(), Some(core::f64::consts::PI));
        assert_eq!(Value::Integer(42).to_f64(), Some(42.0));
        assert_eq!(Value::Boolean(true).to_f64(), Some(1.0));
        assert_eq!(Value::Text("x".into()).to_f64(), None);
    }

    #[test]
    fn time_range_contains_and_overlaps() {
        let r = TimeRange::new(100, 200);
        assert!(r.contains(100));
        assert!(r.contains(199));
        assert!(!r.contains(200));

        let overlap = TimeRange::new(150, 250);
        assert!(r.overlaps(&overlap));

        let before = TimeRange::new(0, 100);
        assert!(!r.overlaps(&before));
    }

    #[test]
    fn write_entry_builder() {
        let entry = WriteEntry::new(SeriesKey::new("cpu"), ts::now())
            .with_field("usage", 0.82f64)
            .with_field("idle", 0.18f64);
        assert_eq!(entry.fields.len(), 2);
    }
}
