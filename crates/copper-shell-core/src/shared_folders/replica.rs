//! Records, clocks and the replica (Mac: `FolderSync/FolderSyncReplica.swift`,
//! `FolderSyncRecords.swift`): every record's latest write, pure.
//!
//! Each device only ever creates files, under fresh random names, and never
//! changes one: a `log` is a batch of one device's changes (`seq` counts up
//! per device), a `snapshot` a device's whole replica. A record is
//! `key → (h: hybrid logical clock, v: value or none for deleted, o: the
//! device and seq that wrote it)`; the later clock wins, per record, so
//! replicas agree whatever order files arrive in, and a file read twice
//! changes nothing.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A value as the Mac's `SyncRecords.encode` writes it: keys sorted, `/`
/// unescaped, a whole double without its `.0` (Swift's `JSONEncoder`). Record
/// values are compared as text, so both sides must write the same bytes.
pub fn encode<T: Serialize>(value: &T) -> String {
    let mut out = String::new();
    match serde_json::to_value(value) {
        Ok(v) => write(&v, &mut out),
        Err(_) => out.push_str("null"),
    }
    out
}

fn write(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (n, k) in keys.into_iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write(&map[k], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => {
                out.push_str(&(f as i64).to_string())
            }
            _ => out.push_str(&n.to_string()),
        },
        other => out.push_str(&other.to_string()),
    }
}

/// [`encode`]'s text back.
pub fn decode<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str(text).ok()
}

/// A hybrid logical clock (`SyncClock`): `wall(ms, base 36, 9 digits).
/// counter(4).device`. Fixed width, so comparing two as strings compares the
/// clocks, and the device breaks ties.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncClock {
    #[serde(default)]
    pub wall: i64,
    #[serde(default)]
    pub count: i64,
    pub device: String,
}

impl SyncClock {
    pub fn new(device: &str) -> SyncClock {
        SyncClock {
            wall: 0,
            count: 0,
            device: device.to_string(),
        }
    }

    /// A stamp for now (ms), never below the newest seen.
    pub fn tick(&mut self, now: i64) -> String {
        if now > self.wall {
            self.wall = now;
            self.count = 0;
        } else {
            self.count += 1;
        }
        stamp(self.wall, self.count, &self.device)
    }

    pub fn observe(&mut self, stamp: &str) {
        if let Some((w, c)) = parse(stamp)
            && (w > self.wall || (w == self.wall && c > self.count))
        {
            self.wall = w;
            self.count = c;
        }
    }
}

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    (copper_core::UnixTime::now().0 * 1000.0) as i64
}

fn base36(mut n: i64, width: usize) -> String {
    let negative = n < 0;
    let mut digits = Vec::new();
    loop {
        let d = (n % 36).unsigned_abs() as u8;
        digits.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        n /= 36;
        if n == 0 {
            break;
        }
    }
    if negative {
        digits.push(b'-');
    }
    digits.reverse();
    let text = String::from_utf8(digits).expect("ASCII");
    format!("{}{text}", "0".repeat(width.saturating_sub(text.len())))
}

/// `SyncClock.stamp`.
pub fn stamp(wall: i64, count: i64, device: &str) -> String {
    format!("{}.{}.{device}", base36(wall, 9), base36(count, 4))
}

/// `SyncClock.parse`.
pub fn parse(stamp: &str) -> Option<(i64, i64)> {
    let mut parts = stamp.splitn(3, '.');
    let (w, c, _) = (parts.next()?, parts.next()?, parts.next()?);
    Some((
        i64::from_str_radix(w, 36).ok()?,
        i64::from_str_radix(c, 36).ok()?,
    ))
}

/// When a stamp was made, in ms.
pub fn wall(stamp: &str) -> i64 {
    parse(stamp).map_or(0, |p| p.0)
}

/// One record's latest write (`SyncRecord`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRecord {
    pub h: String,
    /// Canonical JSON, or none: deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<String>,
    /// `<device>:<seq>`: the log that wrote it.
    pub o: String,
}

impl SyncRecord {
    pub fn origin(&self) -> Option<(&str, i64)> {
        let (device, seq) = self.o.rsplit_once(':')?;
        Some((device, seq.parse().ok()?))
    }
}

/// One change in a log (`SyncOp`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncOp {
    pub k: String,
    pub h: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<String>,
}

/// One sealed file's contents (`SyncFile`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncFile {
    pub v: i64,
    pub kind: String,
    pub device: String,
    /// When, in ms.
    pub at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ops: Option<Vec<SyncOp>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vv: Option<HashMap<String, i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<HashMap<String, SyncRecord>>,
}

impl SyncFile {
    /// A log (`SyncFile.log`).
    pub fn log(device: &str, seq: i64, ops: Vec<SyncOp>, at_ms: f64) -> SyncFile {
        SyncFile {
            v: 1,
            kind: "log".into(),
            device: device.into(),
            at: at_ms,
            seq: Some(seq),
            ops: Some(ops),
            vv: None,
            records: None,
        }
    }

    /// A snapshot.
    pub fn snapshot(
        device: &str,
        vv: HashMap<String, i64>,
        records: HashMap<String, SyncRecord>,
    ) -> SyncFile {
        SyncFile {
            v: 1,
            kind: "snapshot".into(),
            device: device.into(),
            at: 0.0,
            seq: None,
            ops: None,
            vv: Some(vv),
            records: Some(records),
        }
    }
}

/// What the directory holds, merged (`SyncReplica`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncReplica {
    #[serde(default)]
    pub records: HashMap<String, SyncRecord>,
    /// Per device, the highest seq such that every log up to it is in.
    #[serde(default)]
    pub vv: HashMap<String, i64>,
    /// Seqs that came in past a gap.
    #[serde(default)]
    pub extra: HashMap<String, Vec<i64>>,
}

impl SyncReplica {
    /// Whether the log (device, seq) is already in.
    pub fn has(&self, device: &str, seq: i64) -> bool {
        seq <= self.vv.get(device).copied().unwrap_or(0)
            || self.extra.get(device).is_some_and(|e| e.contains(&seq))
    }

    /// Some device's logs arrived past a gap.
    pub fn gaps(&self) -> bool {
        self.extra.values().any(|e| !e.is_empty())
    }

    /// Last writer wins. True when `record` changed what this replica says.
    pub fn merge(&mut self, key: &str, record: SyncRecord) -> bool {
        if self.records.get(key).is_some_and(|have| have.h >= record.h) {
            return false;
        }
        let before = self.records.get(key).and_then(|r| r.v.clone());
        let changed = before != record.v;
        self.records.insert(key.to_string(), record);
        changed
    }

    /// A log, once. The keys whose value changed.
    pub fn ingest_log(&mut self, file: &SyncFile) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        let Some(seq) = file
            .seq
            .filter(|s| file.kind == "log" && !self.has(&file.device, *s))
        else {
            return changed;
        };
        for op in file.ops.iter().flatten() {
            let record = SyncRecord {
                h: op.h.clone(),
                v: op.v.clone(),
                o: format!("{}:{seq}", file.device),
            };
            if self.merge(&op.k, record) {
                changed.insert(op.k.clone());
            }
        }
        self.note(&file.device, seq);
        changed
    }

    fn note(&mut self, device: &str, seq: i64) {
        let mut waiting: BTreeSet<i64> = self
            .extra
            .get(device)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        waiting.insert(seq);
        let mut top = self.vv.get(device).copied().unwrap_or(0);
        while waiting.remove(&(top + 1)) {
            top += 1;
        }
        self.vv.insert(device.to_string(), top);
        let left: Vec<i64> = waiting.into_iter().filter(|s| *s > top).collect();
        if left.is_empty() {
            self.extra.remove(device);
        } else {
            self.extra.insert(device.to_string(), left);
        }
    }

    /// A snapshot: never brings back what this replica saw deleted, and drops
    /// what it covers but no longer holds. The keys whose value changed.
    pub fn ingest_snapshot(&mut self, file: &SyncFile) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        let (Some(covers), Some(incoming)) = (&file.vv, &file.records) else {
            return changed;
        };
        if file.kind != "snapshot" {
            return changed;
        }
        for (key, record) in incoming {
            if !self.records.contains_key(key)
                && record.origin().is_some_and(|(d, s)| self.has(d, s))
            {
                continue;
            }
            if self.merge(key, record.clone()) {
                changed.insert(key.clone());
            }
        }
        let gone: Vec<String> = self
            .records
            .iter()
            .filter(|(key, r)| {
                !incoming.contains_key(*key)
                    && r.origin()
                        .is_some_and(|(d, s)| s <= covers.get(d).copied().unwrap_or(0))
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in gone {
            if self.records.remove(&key).is_some_and(|r| r.v.is_some()) {
                changed.insert(key);
            }
        }
        for (device, top) in covers {
            if *top <= self.vv.get(device).copied().unwrap_or(0) {
                continue;
            }
            let mut waiting: BTreeSet<i64> = self
                .extra
                .get(device)
                .into_iter()
                .flatten()
                .copied()
                .filter(|s| s > top)
                .collect();
            let mut at = *top;
            while waiting.remove(&(at + 1)) {
                at += 1;
            }
            self.vv.insert(device.clone(), at);
            if waiting.is_empty() {
                self.extra.remove(device);
            } else {
                self.extra
                    .insert(device.clone(), waiting.into_iter().collect());
            }
        }
        changed
    }

    /// The live values whose keys pass `filter`.
    pub fn live(&self, filter: impl Fn(&str) -> bool) -> BTreeMap<String, String> {
        self.records
            .iter()
            .filter(|(k, _)| filter(k))
            .filter_map(|(k, r)| Some((k.clone(), r.v.clone()?)))
            .collect()
    }

    /// What a snapshot keeps: tombstones younger than 45 days (90 while a
    /// gap means an older write may still arrive), history younger than 90.
    pub fn kept(&self, now: i64) -> HashMap<String, SyncRecord> {
        let day: i64 = 86_400_000;
        let tombstones = now - if self.gaps() { 90 } else { 45 } * day;
        let history = now - 90 * day;
        self.records
            .iter()
            .filter(|(key, r)| {
                let at = wall(&r.h);
                if r.v.is_none() {
                    at >= tombstones
                } else if key.starts_with("h:") {
                    at >= history
                } else {
                    true
                }
            })
            .map(|(k, r)| (k.clone(), r.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(k: &str, h: &str, v: Option<&str>) -> SyncOp {
        SyncOp {
            k: k.into(),
            h: h.into(),
            v: v.map(str::to_string),
        }
    }

    fn log(device: &str, seq: i64, ops: Vec<SyncOp>) -> SyncFile {
        SyncFile::log(device, seq, ops, 0.0)
    }

    /// `clockStampsSortAsTheyHappen`, and the stamp's exact form
    /// (`SyncClock.stamp`: base 36, 9 and 4 digits).
    #[test]
    fn clock_stamps_sort_as_they_happen() {
        let mut clock = SyncClock::new("aaaa");
        let (one, two, three) = (clock.tick(1_000), clock.tick(1_000), clock.tick(999));
        assert!(one < two && two < three);
        assert_eq!(one, "0000000rs.0000.aaaa");
        clock.observe(&stamp(5_000, 3, "bbbb"));
        assert!(clock.tick(10) > stamp(5_000, 3, "bbbb"));
        assert_eq!(wall(&one), 1_000);
        assert_eq!(stamp(1_764_656_789_123, 40, "x"), "0mio738ub.0014.x");
    }

    /// `replicasAgreeWhateverOrderFilesArriveIn`.
    #[test]
    fn replicas_agree_whatever_order_files_arrive_in() {
        let mut clocks: Vec<SyncClock> =
            ["a", "b", "c"].iter().map(|d| SyncClock::new(d)).collect();
        let mut logs = Vec::new();
        let mut now = 1_000;
        for seq in 1..=3 {
            for (d, clock) in clocks.iter_mut().enumerate() {
                now += i64::from(crate::shared_folders::crypto::random::<1>()[0] % 3);
                let dev = clock.device.clone();
                let ops = vec![
                    op(
                        "bm:shared",
                        &clock.tick(now),
                        Some(&format!("\"{dev}{seq}\"")),
                    ),
                    op(
                        &format!("bm:{dev}{seq}"),
                        &clock.tick(now),
                        (seq != 2 || d != 1).then_some("1"),
                    ),
                ];
                logs.push(log(&dev, seq, ops));
            }
        }
        let mut reference = SyncReplica::default();
        for l in &logs {
            reference.ingest_log(l);
        }
        for _ in 0..50 {
            let mut all: Vec<&SyncFile> = logs.iter().chain(logs.iter()).collect();
            // Fisher–Yates.
            for i in (1..all.len()).rev() {
                let r = u64::from_le_bytes(crate::shared_folders::crypto::random::<8>());
                all.swap(i, (r % (i as u64 + 1)) as usize);
            }
            let mut replica = SyncReplica::default();
            for l in all {
                replica.ingest_log(l);
            }
            assert_eq!(replica.records, reference.records);
            assert_eq!(
                replica.vv,
                HashMap::from([("a".into(), 3), ("b".into(), 3), ("c".into(), 3)])
            );
            assert!(!replica.gaps());
        }
    }

    /// `outOfOrderLogsWaitForTheirGap`.
    #[test]
    fn out_of_order_logs_wait_for_their_gap() {
        let mut r = SyncReplica::default();
        r.ingest_log(&log("a", 2, vec![op("x", "2", Some("2"))]));
        assert!(r.vv["a"] == 0 && r.gaps());
        assert!(
            r.ingest_log(&log("a", 2, vec![op("x", "2", Some("2"))]))
                .is_empty()
        );
        r.ingest_log(&log("a", 1, vec![op("x", "1", Some("1"))]));
        assert!(r.vv["a"] == 2 && !r.gaps() && r.records["x"].v.as_deref() == Some("2"));
    }

    /// `snapshotsKeepDeletionsDeleted`.
    #[test]
    fn snapshots_keep_deletions_deleted() {
        let first = || {
            log(
                "a",
                1,
                vec![op("x", "1", Some("1")), op("y", "1", Some("1"))],
            )
        };
        let second = || log("a", 2, vec![op("x", "2", None)]);
        let mut writer = SyncReplica::default();
        writer.ingest_log(&first());
        let old = SyncFile::snapshot("a", writer.vv.clone(), writer.records.clone());
        writer.ingest_log(&second());
        let mut reader = SyncReplica::default();
        reader.ingest_log(&first());
        reader.ingest_log(&second());
        reader.records.remove("x");
        reader.ingest_snapshot(&old);
        assert!(!reader.records.contains_key("x") && reader.records["y"].v.as_deref() == Some("1"));
        let mut late = SyncReplica::default();
        late.ingest_log(&first());
        let mut compacted = writer.records.clone();
        compacted.remove("x");
        late.ingest_snapshot(&SyncFile::snapshot("a", writer.vv.clone(), compacted));
        assert!(
            !late.records.contains_key("x")
                && late.records["y"].v.as_deref() == Some("1")
                && late.vv["a"] == 2
        );
        assert!(late.ingest_log(&second()).is_empty());
    }

    /// `snapshotsDropOldTombstonesAndHistory`.
    #[test]
    fn snapshots_drop_old_tombstones_and_history() {
        let day: i64 = 86_400_000;
        let now = 200 * day;
        let rec = |ago: i64, v: Option<&str>| SyncRecord {
            h: stamp(now - ago * day, 0, "a"),
            v: v.map(str::to_string),
            o: "a:1".into(),
        };
        let r = SyncReplica {
            records: HashMap::from([
                ("bm:old-gone".into(), rec(50, None)),
                ("bm:new-gone".into(), rec(10, None)),
                ("h:old".into(), rec(100, Some("1"))),
                ("bm:old".into(), rec(100, Some("1"))),
            ]),
            ..Default::default()
        };
        let kept: BTreeSet<String> = r.kept(now).into_keys().collect();
        assert_eq!(
            kept,
            BTreeSet::from(["bm:new-gone".into(), "bm:old".into()])
        );
    }

    /// What Swift's `JSONEncoder` with `[.sortedKeys, .withoutEscapingSlashes]`
    /// writes for these values (Swift drops a whole double's `.0`).
    #[test]
    fn records_encode_as_the_mac_does() {
        #[derive(Serialize)]
        struct Link {
            u: String,
            t: String,
            f: String,
            i: f64,
        }
        let link = Link {
            u: "https://a.com/x?y=1".into(),
            t: "A \"quote\" — ü".into(),
            f: "Reading › Deep".into(),
            i: 3.0,
        };
        assert_eq!(
            encode(&link),
            r#"{"f":"Reading › Deep","i":3,"t":"A \"quote\" — ü","u":"https://a.com/x?y=1"}"#
        );
        assert_eq!(encode(&BTreeMap::from([("n", "Trip")])), r#"{"n":"Trip"}"#);
        assert_eq!(encode(&1.5f64), "1.5");
        // Files: optionals left out, as `encodeIfPresent` does.
        let file = log("dev", 1, vec![op("ln:a", "h", None)]);
        let json = serde_json::to_string(&file).unwrap();
        assert_eq!(
            json,
            r#"{"v":1,"kind":"log","device":"dev","at":0.0,"seq":1,"ops":[{"k":"ln:a","h":"h"}]}"#
        );
        // And a Mac's file reads, `\/` and all.
        let mac = r#"{"at":1764656789123.456,"device":"abc","kind":"log","ops":[{"h":"x","k":"ln:a","v":"{\"u\":\"https:\/\/a\"}"}],"seq":2,"v":1}"#;
        let back: SyncFile = serde_json::from_str(mac).unwrap();
        assert_eq!(
            back.ops.unwrap()[0].v.as_deref(),
            Some(r#"{"u":"https://a"}"#)
        );
    }
}
