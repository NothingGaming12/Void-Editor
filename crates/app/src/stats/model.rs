//! The statistics data: per-day buckets, lifetime totals, the file format
//! and everything computed from them (streaks, the chart, the summary, the
//! JSON export). Pure: no clock, no files, no UI.
//!
//! Only counts, durations and dates. Nothing here can hold a name or a
//! path: the export formats are fixed labels ("MP4 H.264"), never a file.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The file's format version. A newer file is read but never written over.
pub const VERSION: u32 = 1;
/// Days kept one by one; older ones are added to [`Data::rolled`].
pub const KEEP_DAYS: i32 = 400;

// --------------------------------------------------------------------- dates

/// Days since 1970-01-01 of the civil date `y-m-d` (proleptic Gregorian).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i32 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i32 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of day `z` (days since 1970-01-01).
pub fn civil_from_days(z: i32) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// The local day of the Unix time `unix`, local time being `offset` seconds
/// east of UTC at that moment.
pub fn local_day(unix: i64, offset: i64) -> i32 {
    (unix + offset).div_euclid(86_400) as i32
}

/// `2026-12-18`.
pub fn date_text(day: i32) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Reads [`date_text`].
pub fn parse_date(s: &str) -> Option<i32> {
    let mut it = s.trim().splitn(3, '-');
    let y: i32 = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    ((1..=12).contains(&m) && (1..=31).contains(&d) && (1900..=9999).contains(&y)).then(|| days_from_civil(y, m, d))
}

/// Monday = 0 … Sunday = 6 (1970-01-01 was a Thursday).
pub fn weekday(day: i32) -> usize {
    (day + 3).rem_euclid(7) as usize
}

pub const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

mod date_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(day: &i32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::date_text(*day))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i32, D::Error> {
        let s = String::deserialize(d)?;
        super::parse_date(&s).ok_or_else(|| serde::de::Error::custom(format!("not a date: {s:?}")))
    }
}

mod opt_date_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(day: &Option<i32>, s: S) -> Result<S::Ok, S::Error> {
        match day {
            Some(d) => s.serialize_str(&super::date_text(*d)),
            None => s.serialize_str(""),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i32>, D::Error> {
        Ok(super::parse_date(&String::deserialize(d)?))
    }
}

// --------------------------------------------------------------------- data

/// What is counted per day (and, added up, for days rolled out of the list).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Counts {
    /// Seconds the editor was open.
    pub open_secs: u64,
    /// Minutes with keyboard or mouse input in the editor.
    pub active_minutes: u32,
    pub sessions: u32,
    pub splits: u32,
    pub clips_added: u32,
    pub clips_deleted: u32,
    pub undos: u32,
    pub redos: u32,
    pub transitions: u32,
    /// Speed changes and speed ramps.
    pub speed_changes: u32,
    pub zooms: u32,
    pub blurs: u32,
    pub texts: u32,
    pub markers: u32,
    pub exports: u32,
}

impl Counts {
    /// Add `o` field by field.
    pub fn add(&mut self, o: &Counts) {
        self.open_secs = self.open_secs.saturating_add(o.open_secs);
        let n = |a: &mut u32, b: u32| *a = a.saturating_add(b);
        n(&mut self.active_minutes, o.active_minutes);
        n(&mut self.sessions, o.sessions);
        n(&mut self.splits, o.splits);
        n(&mut self.clips_added, o.clips_added);
        n(&mut self.clips_deleted, o.clips_deleted);
        n(&mut self.undos, o.undos);
        n(&mut self.redos, o.redos);
        n(&mut self.transitions, o.transitions);
        n(&mut self.speed_changes, o.speed_changes);
        n(&mut self.zooms, o.zooms);
        n(&mut self.blurs, o.blurs);
        n(&mut self.texts, o.texts);
        n(&mut self.markers, o.markers);
        n(&mut self.exports, o.exports);
    }

    /// The day was used: open a minute or more, or any input.
    pub fn used(&self) -> bool {
        self.open_secs >= 60 || self.active_minutes > 0
    }
}

/// One local day.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Day {
    #[serde(with = "date_serde")]
    pub date: i32,
    #[serde(flatten)]
    pub counts: Counts,
}

/// Totals that are not kept per day.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Lifetime {
    pub longest_session_secs: u64,
    /// The best streak seen, kept when its days roll out of the list.
    pub best_streak: u32,
    /// Timeline time exported, seconds.
    pub exported_secs: f64,
    /// Exports by container and codec ("MP4 H.264", "Audio only MP3").
    pub export_formats: BTreeMap<String, u32>,
    pub biggest_export_bytes: u64,
    /// The fastest export, as a multiple of real time.
    pub fastest_export_x: f64,
    /// Vertical 9:16 versions exported.
    pub vertical_exports: u32,
    pub caption_runs: u32,
    pub captioned_secs: f64,
    pub projects_created: u32,
    pub projects_opened: u32,
    pub media_imported: u32,
    pub imported_secs: f64,
}

/// Everything in `statistics.toml`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Data {
    pub version: u32,
    #[serde(with = "opt_date_serde")]
    pub first_used: Option<i32>,
    /// Days that rolled out of [`Data::days`], added up.
    pub rolled: Counts,
    pub lifetime: Lifetime,
    /// The last [`KEEP_DAYS`] days with any activity, oldest first.
    pub days: Vec<Day>,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            version: VERSION,
            first_used: None,
            rolled: Counts::default(),
            lifetime: Lifetime::default(),
            days: vec![],
        }
    }
}

impl Data {
    /// Nothing recorded yet.
    pub fn is_empty(&self) -> bool {
        self.first_used.is_none() && self.days.is_empty() && self.rolled == Counts::default()
    }

    /// The counts of `day`, created if needed; days older than
    /// [`KEEP_DAYS`] before it are rolled into the totals.
    pub fn day_mut(&mut self, day: i32) -> &mut Counts {
        if self.first_used.is_none_or(|f| day < f) {
            self.first_used = Some(day);
        }
        self.roll(day);
        let i = match self.days.binary_search_by_key(&day, |d| d.date) {
            Ok(i) => i,
            Err(i) => {
                self.days.insert(i, Day { date: day, counts: Counts::default() });
                i
            }
        };
        &mut self.days[i].counts
    }

    /// Add the days older than `KEEP_DAYS` before `today` to `rolled`
    /// (remembering the best streak first, so it outlives them).
    pub fn roll(&mut self, today: i32) {
        let cut = today - KEEP_DAYS + 1;
        if self.days.first().is_none_or(|d| d.date >= cut) {
            return;
        }
        self.lifetime.best_streak = self.lifetime.best_streak.max(longest_run(&self.days));
        let keep = self.days.partition_point(|d| d.date < cut);
        for d in self.days.drain(..keep) {
            self.rolled.add(&d.counts);
        }
    }

    /// Lifetime counts: the rolled days and the kept ones.
    pub fn totals(&self) -> Counts {
        let mut t = self.rolled.clone();
        for d in &self.days {
            t.add(&d.counts);
        }
        t
    }

    fn counts(&self, day: i32) -> Option<&Counts> {
        self.days.binary_search_by_key(&day, |d| d.date).ok().map(|i| &self.days[i].counts)
    }

    /// Consecutive used days up to `today` (today not used yet: up to
    /// yesterday, so a streak is not lost in the morning).
    pub fn current_streak(&self, today: i32) -> u32 {
        let used = |d: i32| self.counts(d).is_some_and(Counts::used);
        let mut day = if used(today) { today } else { today - 1 };
        let mut n = 0;
        while used(day) {
            n += 1;
            day -= 1;
        }
        n
    }

    /// The longest streak ever (kept days, or remembered from rolled ones).
    pub fn best_streak(&self) -> u32 {
        self.lifetime.best_streak.max(longest_run(&self.days))
    }

    /// Active minutes of each of the `n` days ending with `today`, oldest first.
    pub fn last_days(&self, today: i32, n: i32) -> Vec<(i32, u32)> {
        (today - n + 1..=today).map(|d| (d, self.counts(d).map_or(0, |c| c.active_minutes))).collect()
    }

    /// Active minutes by weekday (Monday first) over the kept days.
    pub fn by_weekday(&self) -> [u32; 7] {
        let mut w = [0u32; 7];
        for d in &self.days {
            w[weekday(d.date)] = w[weekday(d.date)].saturating_add(d.counts.active_minutes);
        }
        w
    }

    /// Record a finished session of `secs` seconds.
    pub fn session_length(&mut self, secs: u64) {
        self.lifetime.longest_session_secs = self.lifetime.longest_session_secs.max(secs);
    }
}

/// The longest run of consecutive used days in `days` (sorted).
fn longest_run(days: &[Day]) -> u32 {
    let (mut best, mut run, mut last) = (0u32, 0u32, None::<i32>);
    for d in days.iter().filter(|d| d.counts.used()) {
        run = if last == Some(d.date - 1) { run + 1 } else { 1 };
        best = best.max(run);
        last = Some(d.date);
    }
    best
}

// -------------------------------------------------------------------- loading

/// What reading the file gave.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// No file, or an empty one: start fresh.
    Fresh,
    Ok(Data),
    /// Written by a newer version: shown, never written over.
    Newer(Data),
    /// Not a statistics file (kept aside as `statistics.broken-<date>.toml`).
    Corrupt(String),
}

/// Read the file's text tolerantly: missing fields take defaults, unknown
/// ones are ignored, broken numbers make the file corrupt (never a panic).
pub fn parse(text: &str) -> Loaded {
    if text.trim().is_empty() {
        return Loaded::Fresh;
    }
    match toml::from_str::<Data>(text) {
        Ok(mut d) => {
            d.days.sort_by_key(|x| x.date);
            d.days.dedup_by(|b, a| {
                if a.date == b.date {
                    a.counts.add(&b.counts);
                    true
                } else {
                    false
                }
            });
            for v in [&mut d.lifetime.exported_secs, &mut d.lifetime.fastest_export_x] {
                *v = if v.is_finite() && *v >= 0.0 { *v } else { 0.0 };
            }
            for v in [&mut d.lifetime.captioned_secs, &mut d.lifetime.imported_secs] {
                *v = if v.is_finite() && *v >= 0.0 { *v } else { 0.0 };
            }
            if d.version > VERSION { Loaded::Newer(d) } else { Loaded::Ok(Data { version: VERSION, ..d }) }
        }
        Err(e) => Loaded::Corrupt(e.to_string()),
    }
}

/// The file's text.
pub fn to_toml(d: &Data) -> String {
    toml::to_string_pretty(d).unwrap_or_default()
}

// ------------------------------------------------------------------- reports

/// "3 h 12 min", "45 min", "0 min".
pub fn hours_minutes(secs: u64) -> String {
    let m = secs / 60;
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// "1.4 GB", "820 MB", "12 KB".
pub fn size_text(bytes: u64) -> String {
    const MB: f64 = 1_000_000.0;
    let b = bytes as f64;
    if b >= 1000.0 * MB {
        format!("{:.1} GB", b / (1000.0 * MB))
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else {
        format!("{:.0} KB", b / 1000.0)
    }
}

/// The plain-text summary ("Copy summary").
pub fn summary(d: &Data, today: i32) -> String {
    let t = d.totals();
    let l = &d.lifetime;
    let mut s = String::from("Void Editor statistics\n");
    if let Some(f) = d.first_used {
        s += &format!("Since {}\n", date_text(f));
    }
    s += &format!(
        "\nTime\n  Open: {}\n  Active editing: {}\n  Sessions: {}\n  Longest session: {}\n  Current streak: {} days (best {})\n",
        hours_minutes(t.open_secs),
        hours_minutes(t.active_minutes as u64 * 60),
        t.sessions,
        hours_minutes(l.longest_session_secs),
        d.current_streak(today),
        d.best_streak()
    );
    s += &format!(
        "\nEditing\n  Cuts: {}\n  Clips added: {}\n  Clips deleted: {}\n  Undos: {}\n  Redos: {}\n  Transitions: {}\n  Speed changes: {}\n  Zoom blocks: {}\n  Blur blocks: {}\n  Text clips: {}\n  Markers: {}\n",
        t.splits,
        t.clips_added,
        t.clips_deleted,
        t.undos,
        t.redos,
        t.transitions,
        t.speed_changes,
        t.zooms,
        t.blurs,
        t.texts,
        t.markers
    );
    s += &format!(
        "\nExports\n  Exports: {}\n  Video exported: {:.1} h\n  Biggest file: {}\n  Fastest: {:.1}x real time\n  9:16 versions: {}\n",
        t.exports,
        l.exported_secs / 3600.0,
        size_text(l.biggest_export_bytes),
        l.fastest_export_x,
        l.vertical_exports
    );
    for (format, n) in &l.export_formats {
        s += &format!("  {format}: {n}\n");
    }
    s += &format!(
        "\nCaptions and projects\n  Auto captions runs: {}\n  Minutes transcribed: {:.0}\n  Projects created: {}\n  Projects opened: {}\n  Media files imported: {}\n  Media imported: {}\n",
        l.caption_runs,
        l.captioned_secs / 60.0,
        l.projects_created,
        l.projects_opened,
        l.media_imported,
        hours_minutes(l.imported_secs as u64)
    );
    s
}

/// A JSON string literal (the keys and labels are fixed ASCII, but escape anyway).
fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn json_num(x: f64) -> String {
    if x.is_finite() { format!("{}", (x * 1000.0).round() / 1000.0) } else { "0".into() }
}

fn counts_json(c: &Counts) -> String {
    format!(
        r#""open_seconds":{},"active_minutes":{},"sessions":{},"cuts":{},"clips_added":{},"clips_deleted":{},"undos":{},"redos":{},"transitions":{},"speed_changes":{},"zoom_blocks":{},"blur_blocks":{},"text_clips":{},"markers":{},"exports":{}"#,
        c.open_secs,
        c.active_minutes,
        c.sessions,
        c.splits,
        c.clips_added,
        c.clips_deleted,
        c.undos,
        c.redos,
        c.transitions,
        c.speed_changes,
        c.zooms,
        c.blurs,
        c.texts,
        c.markers,
        c.exports
    )
}

/// "Export statistics…": counts, durations and dates only, as JSON.
pub fn to_json(d: &Data, today: i32) -> String {
    let l = &d.lifetime;
    let formats: Vec<String> = l.export_formats.iter().map(|(k, v)| format!("{}:{v}", json_str(k))).collect();
    let days: Vec<String> = d
        .days
        .iter()
        .map(|x| format!(r#"{{"date":{},{}}}"#, json_str(&date_text(x.date)), counts_json(&x.counts)))
        .collect();
    format!(
        concat!(
            "{{\n",
            "  \"format\": \"void-editor-statistics\",\n",
            "  \"version\": {},\n",
            "  \"exported_on\": {},\n",
            "  \"first_used\": {},\n",
            "  \"current_streak_days\": {},\n",
            "  \"best_streak_days\": {},\n",
            "  \"totals\": {{{}}},\n",
            "  \"lifetime\": {{\"longest_session_seconds\":{},\"exported_video_seconds\":{},\"biggest_export_bytes\":{},\"fastest_export_x_realtime\":{},\"vertical_exports\":{},\"caption_runs\":{},\"captioned_seconds\":{},\"projects_created\":{},\"projects_opened\":{},\"media_imported\":{},\"imported_media_seconds\":{}}},\n",
            "  \"exports_by_format\": {{{}}},\n",
            "  \"days\": [\n    {}\n  ]\n",
            "}}\n"
        ),
        VERSION,
        json_str(&date_text(today)),
        d.first_used.map_or("null".to_string(), |f| json_str(&date_text(f))),
        d.current_streak(today),
        d.best_streak(),
        counts_json(&d.totals()),
        l.longest_session_secs,
        json_num(l.exported_secs),
        l.biggest_export_bytes,
        json_num(l.fastest_export_x),
        l.vertical_exports,
        l.caption_runs,
        json_num(l.captioned_secs),
        l.projects_created,
        l.projects_opened,
        l.media_imported,
        json_num(l.imported_secs),
        formats.join(","),
        days.join(",\n    "),
    )
}
