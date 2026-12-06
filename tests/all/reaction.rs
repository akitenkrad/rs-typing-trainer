use chrono::{TimeZone, Utc};
use rs_typing_trainer::analysis::metrics::{AnalysisSettings, analyze_records};
use rs_typing_trainer::analysis::{analyze, reaction_metrics};
use rs_typing_trainer::config::{Config, ErrorMode};
use rs_typing_trainer::engine::session::{ItemLog, ItemOutcome, KeystrokeKind, KeystrokeLog, SessionLog};
use rs_typing_trainer::layout::builtin_layout;
use rs_typing_trainer::layout::geometry::geometry;
use rs_typing_trainer::practice::menu::{bundled_catalog, evaluate_advance_record};
use rs_typing_trainer::record::SessionRecord;

fn item(idx: u32, shown_us: u64, text: &str, reading: Option<&str>) -> ItemLog {
    ItemLog {
        idx,
        text: text.to_owned(),
        reading: reading.map(str::to_owned),
        kind: None,
        shown_us,
        done_us: None,
        outcome: ItemOutcome::Aborted,
    }
}

fn key(seq: u32, item_idx: u32, t_us: u64, kind: KeystrokeKind, correct: bool) -> KeystrokeLog {
    KeystrokeLog {
        seq,
        t_us,
        release_us: None,
        item_idx,
        pos: 0,
        kind,
        typed: (kind == KeystrokeKind::Char).then(|| if correct { "s" } else { "x" }.to_owned()),
        expected: (kind == KeystrokeKind::Char).then(|| "s".to_owned()),
        correct,
        code: None,
    }
}

fn sample_log() -> SessionLog {
    SessionLog {
        duration_us: 2_000_000,
        error_mode: ErrorMode::Stop,
        items: vec![
            item(0, 100_000, "as", None),
            item(1, 500_000, "し", Some("し")),
            item(2, 900_000, "no keys", None),
        ],
        keystrokes: vec![
            key(0, 0, 300_000, KeystrokeKind::Backspace, false),
            key(1, 0, 420_000, KeystrokeKind::Char, true),
            key(2, 1, 800_000, KeystrokeKind::Char, false),
            key(3, 1, 850_000, KeystrokeKind::Char, true),
        ],
    }
}

fn repeated_log(first_key_correct: usize) -> SessionLog {
    let items = (0..20)
        .map(|index| item(index, u64::from(index) * 500_000, "a", None))
        .collect::<Vec<_>>();
    let keystrokes = (0..20)
        .map(|index| {
            key(
                index,
                index,
                u64::from(index) * 500_000 + 200_000,
                KeystrokeKind::Char,
                index < first_key_correct as u32,
            )
        })
        .collect();
    SessionLog {
        duration_us: 10_000_000,
        error_mode: ErrorMode::Stop,
        items,
        keystrokes,
    }
}

#[test]
fn reaction_uses_first_key_of_any_kind_and_first_char_accuracy() {
    let metrics = reaction_metrics(&sample_log());

    assert_eq!(metrics.times_ms, vec![200.0, 300.0]);
    assert_eq!(metrics.median_ms, Some(250.0));
    assert_eq!(metrics.first_char_correct, 1);
    assert_eq!(metrics.first_char_total, 2);
    assert_eq!(metrics.first_char_accuracy, Some(0.5));
}

#[test]
fn reaction_live_analysis_and_recorded_analysis_use_the_same_values() {
    let log = sample_log();
    let live = reaction_metrics(&log);
    let analysis = analyze(&log);
    let record = SessionRecord::from_log(&Config::default(), log, Utc.with_ymd_and_hms(2026, 12, 6, 0, 0, 0).unwrap());
    let recorded = analyze_records(
        &[record],
        &builtin_layout("qwerty").unwrap(),
        &geometry("ansi").unwrap(),
        AnalysisSettings::default(),
    );

    assert_eq!(analysis.live.reaction_times.len(), live.times_ms.len());
    assert_eq!(analysis.p50_reaction.as_secs_f64() * 1_000.0, live.median_ms.unwrap());
    assert_eq!(recorded.reaction_median_ms, live.median_ms.unwrap());
}

#[test]
fn reaction_advance_requires_95_percent_first_key_accuracy() {
    let condition = &bundled_catalog().unwrap().prescription("reaction.quick").unwrap().levels[0].advance;
    let started = Utc.with_ymd_and_hms(2026, 12, 6, 0, 0, 0).unwrap();
    let passing = SessionRecord::from_log(&Config::default(), repeated_log(19), started);
    let inaccurate = SessionRecord::from_log(&Config::default(), repeated_log(18), started);

    assert_eq!(
        evaluate_advance_record(condition, &passing, Some(300.0)),
        rs_typing_trainer::practice::menu::AdvanceOutcome::Met
    );
    assert_eq!(
        evaluate_advance_record(condition, &inaccurate, Some(300.0)),
        rs_typing_trainer::practice::menu::AdvanceOutcome::NotMet
    );
    assert_eq!(reaction_metrics(&inaccurate.log).median_ms, Some(200.0));
}
