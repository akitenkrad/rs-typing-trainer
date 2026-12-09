//! Design 02 §3.6.1: the baseline interval and the stalls of the rhythm
//! practice, as pure functions of the records.

use chrono::{TimeZone, Utc};
use rs_typing_trainer::analysis::style::{IntervalKey, KeyInterval, within_word_intervals_ms};
use rs_typing_trainer::config::Config;
use rs_typing_trainer::engine::session::{ItemLog, ItemOutcome, KeystrokeKind, KeystrokeLog, SessionLog};
use rs_typing_trainer::practice::rhythm::{
    BAR_LEVELS, BaselineSource, RhythmLive, SLOW_RATIO, STALL_RATIO, StallLevel, TimelineEntry, WordRhythm, bar_char, classify, effective_baseline,
    fit_timeline, history_baseline, live_stall, recent_timeline, review_layout, session_intervals, session_words, stalled_transitions, timeline,
    words_of_item,
};
use rs_typing_trainer::record::SessionRecord;

/// A key of an item: its character, whether it is typed correctly, and the
/// time (ms) since the previous key.
pub type Key = (char, bool, u64);

/// A session of one item per entry of `items` (each a list of keys), typed
/// in order, with `reading` set on every item for a Japanese session.
pub fn record(items: &[Vec<Key>], reading: Option<&str>, minute: u32) -> SessionRecord {
    let mut log = SessionLog::default();
    let mut t_us = 100_000_u64;
    let mut seq = 0_u32;
    for (index, keys) in items.iter().enumerate() {
        let shown = t_us;
        let mut pos = 0_u32;
        let mut text = String::new();
        for (character, correct, gap_ms) in keys {
            t_us += gap_ms * 1_000;
            log.keystrokes.push(KeystrokeLog {
                seq,
                t_us,
                release_us: None,
                item_idx: index as u32,
                pos,
                kind: KeystrokeKind::Char,
                typed: Some(if *correct { character.to_string() } else { "#".to_owned() }),
                expected: Some(character.to_string()),
                correct: *correct,
                code: None,
            });
            seq += 1;
            if *correct {
                pos += 1;
                text.push(*character);
            }
        }
        log.items.push(ItemLog {
            idx: index as u32,
            text: reading.map_or(text, str::to_owned),
            reading: reading.map(str::to_owned),
            kind: None,
            shown_us: shown,
            done_us: Some(t_us),
            outcome: ItemOutcome::Completed,
        });
        t_us += 300_000;
    }
    log.duration_us = t_us;
    let started = Utc.with_ymd_and_hms(2026, 12, 1, 8, minute, 0).unwrap();
    SessionRecord::from_log(&Config::default(), log, started)
}

/// One word typed with these within-word intervals (the first key comes
/// 300 ms after the item is shown).
pub fn word(text: &str, gaps: &[u64]) -> Vec<Key> {
    text.chars()
        .enumerate()
        .map(|(index, character)| (character, true, if index == 0 { 300 } else { gaps[index - 1] }))
        .collect()
}

fn key(character: char, pos: u32, interval: KeyInterval) -> IntervalKey {
    IntervalKey { character, pos, interval }
}

#[test]
fn intervals_are_classified_at_one_and_a_half_and_twice_the_baseline() {
    assert_eq!(SLOW_RATIO, 1.5);
    assert_eq!(STALL_RATIO, 2.0);
    assert_eq!(classify(149.0, 100.0), StallLevel::Even);
    assert_eq!(classify(150.0, 100.0), StallLevel::Slow);
    assert_eq!(classify(199.0, 100.0), StallLevel::Slow);
    assert_eq!(classify(200.0, 100.0), StallLevel::Stall);
    // No baseline, no stall.
    assert_eq!(classify(900.0, 0.0), StallLevel::Even);
    assert_eq!(classify(f64::NAN, 100.0), StallLevel::Even);
}

#[test]
fn the_session_baseline_stands_in_from_eight_intervals_and_history_wins() {
    let seven = [100.0; 7];
    assert_eq!(effective_baseline(None, &seven), None, "no mark before eight intervals");
    let eight = [100.0, 120.0, 140.0, 160.0, 180.0, 200.0, 220.0, 900.0];
    let baseline = effective_baseline(None, &eight).unwrap();
    assert_eq!(baseline.source, BaselineSource::Session);
    assert_eq!(baseline.ms, 170.0);
    let history = effective_baseline(Some(150.0), &eight).unwrap();
    assert_eq!(history.source, BaselineSource::History);
    assert_eq!(history.ms, 150.0);
    assert_eq!(effective_baseline(Some(150.0), &[]).unwrap().ms, 150.0);
}

#[test]
fn the_history_baseline_is_the_median_of_the_latest_ten_sessions_of_the_language() {
    // Eleven English sessions of five within-word intervals each: the oldest
    // is far slower and must not count.
    let mut records = (0..11)
        .map(|minute| {
            let gap = if minute == 0 { 900 } else { 100 + u64::from(minute) };
            record(&[word("abcdef", &[gap; 5])], None, minute)
        })
        .collect::<Vec<_>>();
    // A Japanese session in between counts only for Japanese.
    records.push(record(&[word("kasa", &[50, 50, 50])], Some("かさ"), 30));
    let baseline = history_baseline(&records, "en").unwrap();
    // Minutes 1..=10 give 101..=110 ms, five intervals each.
    assert_eq!(baseline, 105.5);
    // Japanese has three intervals: too few (fewer than 30).
    assert_eq!(history_baseline(&records, "ja"), None);
    assert_eq!(history_baseline(&records[..5], "en"), None, "25 intervals are too few");
}

#[test]
fn words_follow_the_style_definition_of_within_word_intervals() {
    // A sentence item: «ab cde» with a mistype between c and d, so c→d is no
    // within-word interval, and the pause before c is a word start.
    let items = vec![
        vec![
            ('a', true, 300),
            ('b', true, 120),
            (' ', true, 90),
            ('c', true, 400),
            ('d', false, 80),
            ('d', true, 200),
            ('e', true, 130),
        ],
        word("xyz", &[110, 260]),
    ];
    let record = record(&items, None, 0);
    let words = session_words(&record);
    assert_eq!(words.len(), 3);
    assert_eq!(words[0].chars, vec!['a', 'b']);
    assert_eq!(words[0].gaps, vec![Some(120.0)]);
    assert_eq!(words[1].chars, vec!['c', 'd', 'e']);
    assert_eq!(words[1].gaps, vec![None, Some(130.0)]);
    assert_eq!(words[1].positions, vec![3, 4, 5]);
    assert_eq!(words[2].gaps, vec![Some(110.0), Some(260.0)]);
    // The same intervals as the rhythm grade's.
    assert_eq!(session_intervals(&words), within_word_intervals_ms(&record));
    assert_eq!(session_intervals(&words), vec![120.0, 130.0, 110.0, 260.0]);
}

#[test]
fn an_item_splits_into_words_at_spaces_and_word_starts() {
    let keys = [
        key('a', 0, KeyInterval::None),
        key('b', 1, KeyInterval::WithinWord(100.0)),
        key(' ', 2, KeyInterval::None),
        key('c', 3, KeyInterval::WordStart(300.0)),
        key('d', 4, KeyInterval::WithinWord(140.0)),
    ];
    let words = words_of_item(7, &keys);
    assert_eq!(words.len(), 2);
    assert!(words.iter().all(|word| word.item_idx == 7));
    assert_eq!(words[1].chars, vec!['c', 'd']);
    assert_eq!(words[1].gaps, vec![Some(140.0)]);
}

#[test]
fn stalled_transitions_are_counted_and_ordered_by_count_then_mean() {
    let words = vec![
        WordRhythm {
            item_idx: 0,
            chars: "there".chars().collect(),
            positions: (0..5).collect(),
            gaps: vec![Some(100.0), Some(100.0), Some(230.0), Some(160.0)],
        },
        WordRhythm {
            item_idx: 1,
            chars: "here".chars().collect(),
            positions: (0..4).collect(),
            gaps: vec![Some(100.0), Some(250.0), Some(140.0)],
        },
        WordRhythm {
            item_idx: 2,
            chars: "aqz".chars().collect(),
            positions: (0..3).collect(),
            gaps: vec![Some(400.0), None],
        },
    ];
    let rows = stalled_transitions(&words, 100.0);
    let summary = rows.iter().map(|row| (row.label(), row.count, row.mean_ms)).collect::<Vec<_>>();
    assert_eq!(
        summary,
        vec![("e→r".to_owned(), 2, 240.0), ("a→q".to_owned(), 1, 400.0), ("r→e".to_owned(), 1, 160.0),]
    );
}

#[test]
fn the_time_series_has_breaks_between_words_and_keeps_the_largest_when_narrowed() {
    let words = vec![
        WordRhythm {
            item_idx: 0,
            chars: vec!['a', 'b', 'c'],
            positions: vec![0, 1, 2],
            gaps: vec![Some(100.0), Some(300.0)],
        },
        WordRhythm {
            item_idx: 1,
            chars: vec!['d'],
            positions: vec![0],
            gaps: vec![],
        },
        WordRhythm {
            item_idx: 2,
            chars: vec!['e', 'f'],
            positions: vec![0, 1],
            gaps: vec![Some(120.0)],
        },
    ];
    let entries = timeline(&words);
    assert_eq!(
        entries,
        vec![
            TimelineEntry::Interval(100.0),
            TimelineEntry::Interval(300.0),
            TimelineEntry::Break,
            TimelineEntry::Interval(120.0),
        ]
    );
    assert_eq!(fit_timeline(&entries, 4), entries);
    // Too narrow: the breaks go first, then runs show their largest.
    assert_eq!(fit_timeline(&entries, 3).len(), 3);
    assert!(!fit_timeline(&entries, 3).contains(&TimelineEntry::Break));
    assert_eq!(
        fit_timeline(&entries, 2),
        vec![TimelineEntry::Interval(100.0), TimelineEntry::Interval(300.0)]
    );
    let many = (0..100)
        .map(|index| TimelineEntry::Interval(if index == 57 { 999.0 } else { 100.0 }))
        .collect::<Vec<_>>();
    let narrow = fit_timeline(&many, 10);
    assert_eq!(narrow.len(), 10);
    assert!(narrow.contains(&TimelineEntry::Interval(999.0)), "a stall never disappears");
    // The band: the last two intervals with the break between them.
    assert_eq!(
        recent_timeline(&entries, 2),
        vec![TimelineEntry::Interval(300.0), TimelineEntry::Break, TimelineEntry::Interval(120.0)]
    );
    assert_eq!(recent_timeline(&entries, 1), vec![TimelineEntry::Interval(120.0)]);
}

#[test]
fn bars_are_full_at_two_and_a_half_times_the_baseline() {
    assert_eq!(bar_char(0.0, 100.0), BAR_LEVELS[0]);
    assert_eq!(bar_char(250.0, 100.0), '█');
    assert_eq!(bar_char(900.0, 100.0), '█');
    assert!(bar_char(100.0, 100.0) < bar_char(200.0, 100.0));
}

#[test]
fn the_live_stall_needs_a_baseline_and_the_inside_of_a_word() {
    assert!(live_stall(Some(100.0), 150.0, true));
    assert!(!live_stall(Some(100.0), 149.0, true));
    assert!(!live_stall(Some(100.0), 500.0, false), "the pause before a word is no stall");
    assert!(!live_stall(None, 500.0, true));
}

fn there() -> WordRhythm {
    WordRhythm {
        item_idx: 0,
        chars: "there".chars().collect(),
        positions: (0..5).collect(),
        gaps: vec![Some(90.0), Some(100.0), Some(230.0), Some(110.0)],
    }
}

#[test]
fn the_review_row_puts_each_bar_between_its_two_letters() {
    let layout = review_layout(&there(), Some(100.0), 0, 18, 80);
    assert_eq!(layout.letters, "t h e r e");
    assert!(layout.show_note);
    let columns = layout.bars.iter().map(|bar| bar.0).collect::<Vec<_>>();
    assert_eq!(columns, vec![1, 3, 5, 7]);
    assert_eq!(layout.bars[2].2, StallLevel::Stall);
    assert_eq!(layout.bars[0].2, StallLevel::Even);
    // Without a baseline the letters stay and the bars wait.
    assert!(review_layout(&there(), None, 0, 18, 80).bars.is_empty());
}

#[test]
fn a_narrow_review_row_drops_the_label_then_cuts_around_the_longest_interval_then_the_note() {
    let long = WordRhythm {
        item_idx: 0,
        chars: "internationalization".chars().collect(),
        positions: (0..20).collect(),
        gaps: (0..19).map(|index| Some(if index == 14 { 400.0 } else { 100.0 })).collect(),
    };
    // Room for everything.
    let full = review_layout(&long, Some(100.0), 4, 18, 80);
    assert!(full.show_label && full.show_note);
    assert_eq!(full.letters_width(), 39);
    // The label goes first.
    let no_label = review_layout(&long, Some(100.0), 4, 18, 60);
    assert!(!no_label.show_label && no_label.show_note);
    assert!(no_label.width(4, 18) <= 60);
    // Then the letters are cut around the longest interval (z→a, letters 14 and 15).
    let cut = review_layout(&long, Some(100.0), 4, 18, 40);
    assert!(cut.show_note, "{cut:?}");
    assert!(cut.width(4, 18) <= 40, "{cut:?}");
    assert!(cut.letters.starts_with('…') || cut.letters.ends_with('…'), "{cut:?}");
    let letters = cut.letters.chars().collect::<Vec<_>>();
    let longest = cut
        .bars
        .iter()
        .find(|bar| bar.2 == StallLevel::Stall)
        .expect("the longest interval stays");
    assert_eq!((letters[longest.0 - 1], letters[longest.0 + 1]), ('z', 'a'), "{cut:?}");
    // Then the note.
    let tiny = review_layout(&long, Some(100.0), 4, 18, 12);
    assert!(!tiny.show_note && !tiny.show_label);
    assert!(tiny.letters_width() <= 12, "{tiny:?}");
    assert!(tiny.bars.iter().any(|bar| bar.2 == StallLevel::Stall), "{tiny:?}");
}

#[test]
fn full_width_letters_are_counted_by_their_width() {
    let wide = WordRhythm {
        item_idx: 0,
        chars: vec!['あ', 'い', 'う'],
        positions: vec![0, 1, 2],
        gaps: vec![Some(100.0), Some(300.0)],
    };
    let layout = review_layout(&wide, Some(100.0), 0, 0, 80);
    assert_eq!(layout.letters, "あ い う");
    assert_eq!(layout.letters_width(), 8);
    assert_eq!(layout.bars.iter().map(|bar| bar.0).collect::<Vec<_>>(), vec![2, 5]);
    let narrow = review_layout(&wide, Some(100.0), 0, 0, 7);
    assert_eq!(narrow.letters, "… い う");
    assert!(narrow.letters_width() <= 7);
}

#[test]
fn the_live_rhythm_keeps_the_history_baseline_and_finds_the_review_word() {
    let history = (0..10)
        .map(|minute| record(&[word("abcdefg", &[100; 6])], None, minute))
        .collect::<Vec<_>>();
    let mut live = RhythmLive::new(&history);
    assert_eq!(live.history_en, Some(100.0));
    assert_eq!(live.history_ja, None);
    let session = record(&[word("abc", &[100, 300]), word("de", &[90])], None, 40);
    live.update(&session);
    let snapshot = &live.snapshot;
    assert_eq!(snapshot.baseline_ms(), Some(100.0));
    assert_eq!(snapshot.review_word().unwrap().chars, vec!['d', 'e']);
    assert_eq!(snapshot.stall_marks(0), vec![(2, StallLevel::Stall)]);
    assert!(snapshot.stall_marks(1).is_empty());
    // A Japanese session has no Japanese history: its own median stands in
    // only from eight intervals.
    let japanese = record(&[word("kasa", &[100, 100, 300])], Some("かさ"), 41);
    live.update(&japanese);
    assert_eq!(live.snapshot.baseline, None);
    assert!(live.snapshot.stall_marks(0).is_empty());
}

#[test]
fn the_metronome_settings_and_records_of_earlier_versions_still_load() {
    // `[rhythm] bpm` and `bell` are accepted and have no effect.
    let config: Config = toml::from_str("[rhythm]\nbpm = 270.0\nbell = true\n").unwrap();
    assert_eq!(config.rhythm, rs_typing_trainer::config::RhythmConfig::default());
    // A saved metronome session (bpm and beat deviation in `mode_params`)
    // still round-trips through the DB and feeds the baseline.
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let gaps = [100_u64; 39];
    let mut old = record(&[word(&"a".repeat(40), &gaps)], None, 0);
    old.header.mode = "rhythm".to_owned();
    old.header.mode_params = r#"{"bpm":270.0,"bell":true,"deviation_ms":12.5}"#.to_owned();
    rs_typing_trainer::record::db::save(&path, &old).unwrap();
    let records = rs_typing_trainer::record::db::load_records_filtered(&path, None, Some("rhythm")).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(history_baseline(&records, "en"), Some(100.0));
    assert_eq!(rs_typing_trainer::record::db::list(&path).unwrap().len(), 1);
}
