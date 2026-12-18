use super::model::*;
use super::*;

/// A fresh folder of its own under the temp folder.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("void-stats-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Noon UTC on `y-m-d`, at `offset`.
fn at(y: i32, m: u32, d: u32, secs_into_day: f64, offset: i64) -> Now {
    Now { unix: days_from_civil(y, m, d) as f64 * 86_400.0 + secs_into_day - offset as f64, offset }
}

fn memory() -> Stats {
    let now = at(2026, 12, 18, 0.0, 0);
    Stats::open_at(None, true, true, now)
}

#[test]
fn civil_dates_round_trip_and_weekdays_are_right() {
    for z in [-1000, 0, 1, 59, 365, 10_957, 20_805, 30_000] {
        let (y, m, d) = civil_from_days(z);
        assert_eq!(days_from_civil(y, m, d), z);
        assert_eq!(parse_date(&date_text(z)), Some(z));
    }
    assert_eq!(date_text(0), "1970-01-01");
    assert_eq!(date_text(days_from_civil(2024, 2, 29)), "2024-02-29");
    assert_eq!(WEEKDAYS[weekday(0)], "Thu");
    assert_eq!(WEEKDAYS[weekday(days_from_civil(2026, 12, 18))], "Fri");
    assert_eq!(parse_date("2026-13-01"), None);
    assert_eq!(parse_date("yesterday"), None);
}

#[test]
fn days_are_local_days_across_midnight_and_a_dst_change() {
    // 23:30 local in UTC+1 is already the next day in UTC+2, the same in UTC.
    let unix = days_from_civil(2026, 3, 28) as i64 * 86_400 + 22 * 3600 + 30 * 60; // 22:30 UTC
    assert_eq!(local_day(unix, 3600), days_from_civil(2026, 3, 28), "23:30 in winter time");
    assert_eq!(local_day(unix, 7200), days_from_civil(2026, 3, 29), "00:30 in summer time");
    assert_eq!(local_day(unix, -5 * 3600), days_from_civil(2026, 3, 28));

    // A session across midnight: each day gets its own minutes and time.
    let mut s = memory();
    let mut t = at(2026, 12, 18, 86_400.0 - 90.0, 3600); // 23:58:30 local
    for _ in 0..4 {
        s.tick_at(t, true);
        t.unix += 30.0;
    }
    let d18 = days_from_civil(2026, 12, 18);
    let days: Vec<_> = s.data.days.iter().map(|d| (d.date, d.counts.active_minutes, d.counts.sessions)).collect();
    assert_eq!(days, [(d18, 2, 1), (d18 + 1, 1, 0)], "23:58, 23:59 and 00:00; one session");

    // The night the clocks go forward (UTC+1 to UTC+2 at 01:00 UTC): a moment
    // just before and just after belong to the same local day.
    let mut s = memory();
    let change = days_from_civil(2026, 3, 29) as f64 * 86_400.0 + 3600.0;
    s.tick_at(Now { unix: change - 60.0, offset: 3600 }, true);
    s.tick_at(Now { unix: change + 60.0, offset: 7200 }, true);
    assert_eq!(s.data.days.len(), 1);
    assert_eq!(s.data.days[0].date, days_from_civil(2026, 3, 29));
    assert_eq!(s.data.days[0].counts.active_minutes, 2);
}

#[test]
fn a_minute_is_active_only_with_input_in_it() {
    let mut s = memory();
    let t0 = at(2026, 12, 18, 10.0 * 3600.0, 0);
    // Input 3 times in one minute: one active minute.
    for k in 0..3 {
        s.tick_at(Now { unix: t0.unix + k as f64 * 10.0, ..t0 }, true);
    }
    // Five idle minutes (the editor open, no input): open time, no active minutes.
    for k in 1..=10 {
        s.tick_at(Now { unix: t0.unix + 30.0 + k as f64 * 30.0, ..t0 }, false);
    }
    // Input again in a later minute.
    s.tick_at(Now { unix: t0.unix + 400.0, ..t0 }, true);
    let c = &s.data.days[0].counts;
    assert_eq!(c.active_minutes, 2);
    assert_eq!(c.open_secs, 400);
    assert_eq!(c.sessions, 1);
    assert_eq!(s.data.lifetime.longest_session_secs, 400);
    // A long gap (the computer slept) counts at most two minutes.
    s.tick_at(Now { unix: t0.unix + 400.0 + 3600.0, ..t0 }, false);
    assert_eq!(s.data.days[0].counts.open_secs, 400 + MAX_GAP_SECS as u64);
}

fn used(d: &mut Data, day: i32) {
    d.day_mut(day).active_minutes += 5;
}

#[test]
fn streaks_count_consecutive_used_days() {
    let today = days_from_civil(2026, 12, 18);
    let mut d = Data::default();
    assert_eq!((d.current_streak(today), d.best_streak()), (0, 0));
    for k in [10, 9, 8, 7, 3, 2, 1] {
        used(&mut d, today - k);
    }
    assert_eq!(d.current_streak(today), 3, "up to yesterday when today is not used yet");
    assert_eq!(d.best_streak(), 4);
    used(&mut d, today);
    assert_eq!(d.current_streak(today), 4);
    assert_eq!(d.current_streak(today + 2), 0, "a missed day ends it");
    // A day that was only opened for a few seconds doesn't count.
    d.day_mut(today + 1).open_secs = 20;
    assert_eq!(d.current_streak(today + 1), 4);
}

#[test]
fn old_days_roll_into_the_totals_and_the_best_streak_survives() {
    let start = days_from_civil(2025, 1, 1);
    let mut d = Data::default();
    for k in 0..10 {
        used(&mut d, start + k);
        d.day_mut(start + k).splits += 2;
    }
    let before = d.totals();
    assert_eq!(d.best_streak(), 10);
    // A year and a half later: the old days leave the list, not the totals.
    let later = start + 600;
    used(&mut d, later);
    assert!(d.days.iter().all(|x| x.date > later - KEEP_DAYS), "{:?}", d.days.first());
    assert_eq!(d.days.len(), 1);
    assert_eq!(d.rolled.splits, 20);
    assert_eq!(d.totals().splits, before.splits);
    assert_eq!(d.totals().active_minutes, before.active_minutes + 5);
    assert_eq!(d.best_streak(), 10, "remembered");
    assert_eq!(d.first_used, Some(start));
    // A day exactly KEEP_DAYS - 1 back stays.
    let mut d = Data::default();
    used(&mut d, later - KEEP_DAYS + 1);
    used(&mut d, later);
    assert_eq!(d.days.len(), 2);
}

#[test]
fn the_loader_tolerates_empty_broken_newer_and_partial_files() {
    assert_eq!(parse(""), Loaded::Fresh);
    assert_eq!(parse("  \n"), Loaded::Fresh);
    assert!(matches!(parse("this is { not toml"), Loaded::Corrupt(_)));
    assert!(matches!(parse("[[days]]\ndate = \"someday\"\n"), Loaded::Corrupt(_)));
    assert!(matches!(parse("version = \"one\""), Loaded::Corrupt(_)));
    // Missing fields take defaults; unknown ones are ignored.
    let Loaded::Ok(d) = parse("version = 1\nfuture_thing = 3\n[[days]]\ndate = \"2026-12-01\"\nsplits = 4\n") else {
        panic!()
    };
    assert_eq!(d.days[0].counts.splits, 4);
    assert_eq!(d.days[0].counts.active_minutes, 0);
    assert_eq!(d.first_used, None);
    // Out of order and duplicated days are sorted and merged.
    let Loaded::Ok(d) = parse(
        "[[days]]\ndate = \"2026-12-02\"\nsplits = 1\n[[days]]\ndate = \"2026-12-01\"\nsplits = 2\n[[days]]\ndate = \"2026-12-02\"\nsplits = 3\n",
    ) else {
        panic!()
    };
    assert_eq!(d.days.iter().map(|x| x.counts.splits).collect::<Vec<_>>(), [2, 4]);
    // Non-finite numbers are zeroed.
    let Loaded::Ok(d) = parse("[lifetime]\nexported_secs = nan\nfastest_export_x = inf\n") else { panic!() };
    assert_eq!((d.lifetime.exported_secs, d.lifetime.fastest_export_x), (0.0, 0.0));
    // A newer version is read but flagged.
    assert!(matches!(parse("version = 7\n"), Loaded::Newer(_)));
    // Everything round-trips.
    let mut d = Data::default();
    used(&mut d, 20_000);
    d.lifetime.export_formats.insert("MP4 H.264".into(), 2);
    d.lifetime.exported_secs = 12.5;
    assert_eq!(parse(&to_toml(&d)), Loaded::Ok(d));
}

#[test]
fn a_broken_file_is_kept_aside_once_and_a_newer_one_is_never_written() {
    let dir = scratch("broken");
    let path = dir.join(FILE);
    let now = at(2026, 12, 18, 3600.0, 0);
    std::fs::write(&path, "garbage = = =").unwrap();
    let mut s = Stats::open_at(Some(path.clone()), true, true, now);
    assert!(s.data.is_empty() && s.note.as_deref().is_some_and(|n| n.contains("broken-2026-12-18")));
    assert_eq!(std::fs::read_to_string(broken_path(&path, now.day())).unwrap(), "garbage = = =");
    assert!(!path.exists());
    s.record_at(Event::Split, now);
    s.flush(now.unix);
    s.sync();
    assert!(matches!(parse(&std::fs::read_to_string(&path).unwrap()), Loaded::Ok(_)));

    std::fs::write(&path, "version = 99\n[[days]]\ndate = \"2026-12-01\"\nsplits = 9\n").unwrap();
    let mut s = Stats::open_at(Some(path.clone()), true, true, now);
    assert_eq!(s.read_only(), Some(&ReadOnly::Newer));
    s.record_at(Event::Split, now);
    s.flush(now.unix + 100.0);
    s.shutdown(Duration::from_secs(2));
    assert!(std::fs::read_to_string(&path).unwrap().starts_with("version = 99"), "left alone");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn writes_are_atomic_throttled_and_off_the_ui_thread() {
    let dir = scratch("write");
    let path = dir.join(FILE);
    let t = at(2026, 12, 18, 3600.0, 0);
    let mut s = Stats::open_at(Some(path.clone()), true, true, t);
    s.record_at(Event::Undo, t);
    s.flush_if_due(t.unix + 10.0);
    s.sync();
    assert!(!path.exists(), "not within a minute of the last write");
    s.flush_if_due(t.unix + FLUSH_SECS);
    s.sync();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("undos = 1"), "{text}");
    // Nothing changed: no write.
    std::fs::remove_file(&path).unwrap();
    s.flush_if_due(t.unix + 10.0 * FLUSH_SECS);
    s.sync();
    assert!(!path.exists());
    // No temp file is left next to it.
    s.record_at(Event::Redo, t);
    s.shutdown(Duration::from_secs(2));
    let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, [std::ffi::OsString::from(FILE)]);
    // A write over an existing file replaces it whole.
    let mut d = Data::default();
    d.day_mut(1).splits = 1;
    write(&path, &d).unwrap();
    assert_eq!(parse(&std::fs::read_to_string(&path).unwrap()), Loaded::Ok(d));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tracking_off_counts_and_writes_nothing_and_keeps_the_data() {
    let dir = scratch("off");
    let path = dir.join(FILE);
    let t = at(2026, 12, 18, 3600.0, 0);
    let mut s = Stats::open_at(Some(path.clone()), true, true, t);
    s.record_at(Event::Split, t);
    s.set_enabled(false);
    s.sync();
    let kept = std::fs::read_to_string(&path).unwrap();
    assert!(kept.contains("splits = 1"), "what was counted before is kept: {kept}");
    let before = s.data.clone();
    s.record_at(Event::Split, t);
    s.record_at(
        Event::Export(ExportFacts {
            format: "MP4 H.264".into(),
            video_secs: 5.0,
            bytes: 1,
            wall_secs: 1.0,
            vertical: false,
        }),
        t,
    );
    s.tick_at(Now { unix: t.unix + 30.0, ..t }, true);
    s.flush(t.unix + 1000.0);
    s.shutdown(Duration::from_secs(2));
    assert_eq!(s.data, before);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), kept);
    // Off from the start: nothing at all, not even a file.
    let dir2 = scratch("off2");
    let p2 = dir2.join(FILE);
    let mut s = Stats::open_at(Some(p2.clone()), false, true, t);
    s.tick_at(t, true);
    s.record_at(Event::Undo, t);
    s.shutdown(Duration::from_secs(2));
    assert!(s.data.is_empty() && !p2.exists());
    // A read-only run (bench, screenshot) shows the file and never writes.
    std::fs::write(&p2, &kept).unwrap();
    let mut s = Stats::open_at(Some(p2.clone()), true, false, t);
    assert_eq!(s.data.totals().splits, 1);
    s.record_at(Event::Split, t);
    s.shutdown(Duration::from_secs(2));
    assert_eq!(std::fs::read_to_string(&p2).unwrap(), kept);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

#[test]
fn reset_forgets_everything_and_removes_the_file() {
    let dir = scratch("reset");
    let path = dir.join(FILE);
    let t = at(2026, 12, 18, 3600.0, 0);
    let mut s = Stats::open_at(Some(path.clone()), true, true, t);
    s.tick_at(t, true);
    s.record_at(Event::Marker, t);
    s.flush(t.unix);
    s.sync();
    assert!(path.exists());
    s.reset();
    s.sync();
    assert!(!path.exists() && s.data.is_empty());
    // Counting goes on afterwards, from zero.
    s.record_at(Event::Marker, t);
    assert_eq!(s.data.totals().markers, 1);
    s.shutdown(Duration::from_secs(2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn edits_map_to_events_and_an_undo_is_not_an_edit() {
    assert_eq!(edit_events("Split", (3, 4)), [Event::Split]);
    assert_eq!(edit_events("Place clip", (3, 5)), [Event::ClipsAdded(2)], "video and its linked audio");
    assert_eq!(edit_events("Ripple delete", (5, 2)), [Event::ClipsDeleted(3)]);
    assert_eq!(edit_events("Delete", (5, 5)), [], "deleting a block removes no clip");
    assert_eq!(edit_events("Speed ramp", (5, 9)), [Event::SpeedChange], "a ramp is a speed change, not new clips");
    assert_eq!(edit_events("Add zoom", (1, 1)), [Event::ZoomBlock]);
    assert_eq!(edit_events("Add marker", (1, 1)), [Event::Marker]);
    for label in ["Undo", "Redo", "Trim", "Move clip", "Transform", "Timeline move", "Fade"] {
        assert!(edit_events(label, (2, 2)).is_empty(), "{label}");
    }
    // Undo counts as an undo only (the app records Event::Undo, never an edit).
    let mut s = memory();
    let t = at(2026, 12, 18, 3600.0, 0);
    for e in edit_events("Split", (1, 2)) {
        s.record_at(e, t);
    }
    s.record_at(Event::Undo, t);
    let c = s.data.totals();
    assert_eq!((c.splits, c.undos, c.redos), (1, 1, 0));
}

fn sample() -> (Data, i32) {
    let today = days_from_civil(2026, 12, 18);
    let mut s = memory();
    let t = Now { unix: today as f64 * 86_400.0 + 3600.0, offset: 0 };
    for k in 0..3 {
        let n = Now { unix: t.unix - k as f64 * 86_400.0, ..t };
        s.tick_at(Now { unix: n.unix - 120.0, ..n }, true);
        s.tick_at(n, true);
        s.record_at(Event::Split, n);
    }
    s.record_at(
        Event::Export(ExportFacts {
            format: "MP4 H.264".into(),
            video_secs: 600.0,
            bytes: 1_500_000_000,
            wall_secs: 150.0,
            vertical: false,
        }),
        t,
    );
    s.record_at(
        Event::Export(ExportFacts {
            format: "MP4 H.264".into(),
            video_secs: 60.0,
            bytes: 10,
            wall_secs: 10.0,
            vertical: true,
        }),
        t,
    );
    s.record_at(
        Event::Export(ExportFacts {
            format: "Audio only MP3".into(),
            video_secs: 60.0,
            bytes: 5,
            wall_secs: 0.0,
            vertical: false,
        }),
        t,
    );
    s.record_at(Event::Captions(300.0), t);
    s.record_at(Event::MediaImported(2, 3600.0), t);
    s.record_at(Event::ProjectCreated, t);
    s.record_at(Event::ProjectOpened, t);
    (s.data.clone(), today)
}

#[test]
fn the_summary_uses_the_real_numbers() {
    let (d, today) = sample();
    let text = summary(&d, today);
    for want in [
        "Since 2026-12-16",
        "Cuts: 3",
        "Exports: 3",
        "Video exported: 0.2 h",
        "Biggest file: 1.5 GB",
        "Fastest: 6.0x real time",
        "9:16 versions: 1",
        "MP4 H.264: 2",
        "Audio only MP3: 1",
        "Auto captions runs: 1",
        "Minutes transcribed: 5",
        "Media files imported: 2",
        "Current streak: 3 days (best 3)",
        "Sessions: 1",
    ] {
        assert!(text.contains(want), "{want:?} missing from:\n{text}");
    }
    assert!(!text.contains(['→', '←']));
    // An empty record says zeros, not garbage.
    let empty = summary(&Data::default(), today);
    assert!(empty.contains("Exports: 0") && !empty.contains("Since"));
}

#[test]
fn the_json_export_has_numbers_and_dates_only() {
    let (d, today) = sample();
    let json = to_json(&d, today);
    assert!(json.starts_with("{\n  \"format\": \"void-editor-statistics\""));
    for want in [
        "\"version\": 1",
        "\"exported_on\": \"2026-12-18\"",
        "\"first_used\": \"2026-12-16\"",
        "\"cuts\":3",
        "\"exports_by_format\": {\"Audio only MP3\":1,\"MP4 H.264\":2}",
        "\"fastest_export_x_realtime\":6",
        "{\"date\":\"2026-12-16\",",
    ] {
        assert!(json.contains(want), "{want:?} missing from:\n{json}");
    }
    // Balanced and free of anything that looks like a path or a name.
    assert_eq!(json.matches('{').count(), json.matches('}').count());
    assert_eq!(json.matches('[').count(), json.matches(']').count());
    assert!(!json.contains(['/', '\\']) && !json.contains(".mp4") && !json.contains(".void"));
    // Every string value is a date, a fixed label or the format name.
    let strings: Vec<&str> = json.split('"').skip(1).step_by(2).collect();
    for s in strings {
        let ok = parse_date(s).is_some()
            || s.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c == '-')
            || ["MP4 H.264", "Audio only MP3"].contains(&s);
        assert!(ok, "unexpected string {s:?}");
    }
    let empty = to_json(&Data::default(), today);
    assert!(empty.contains("\"first_used\": null") && empty.contains("\"days\": [\n    \n  ]"));
}
