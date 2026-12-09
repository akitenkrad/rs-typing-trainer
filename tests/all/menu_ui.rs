use std::time::{Duration, Instant};

use chrono::{TimeZone, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rs_typing_trainer::app::Screen;
use rs_typing_trainer::config::{BenchSeries, Config, ModeKind};
use rs_typing_trainer::engine::item::Item;
use rs_typing_trainer::engine::session::Session;
use rs_typing_trainer::practice::menu::{AdvanceOutcome, bundled_catalog, evaluate_current_advance};
use rs_typing_trainer::record::{SessionModeParams, SessionRecord};
use rs_typing_trainer::ui;

use crate::common;
use common::{test_app, test_app_at};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn render(app: &rs_typing_trainer::app::App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| ui::render(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>())
        .collect()
}

fn base_config() -> Config {
    let mut config = Config::default();
    config.session.duration_seconds = 17;
    config.session.preview_items = 2;
    config.session.result_input_delay_ms = 0;
    config.adaptive.drill_ratio = 0.8;
    config.ui.animation_enabled = false;
    config
}

fn open_menu(app: &mut rs_typing_trainer::app::App, now: Instant) {
    app.handle_key_at(key(KeyCode::Char('m')), now);
    assert_eq!(app.screen, Screen::Menu);
}

fn finish_selected_step(app: &mut rs_typing_trainer::app::App, now: Instant) {
    app.handle_key_at(key(KeyCode::Enter), now);
    assert!(matches!(app.screen, Screen::Briefing));
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(10));
    assert!(matches!(app.screen, Screen::Countdown { .. }));
    app.on_tick_at(Duration::from_secs(3), now + Duration::from_secs(4)).unwrap();
    assert_eq!(app.screen, Screen::Playing);
    let seconds = app.config.session.duration_seconds;
    app.on_tick_at(Duration::from_secs(seconds), now + Duration::from_secs(seconds + 5))
        .unwrap();
    assert_eq!(app.screen, Screen::Result);
}

#[test]
fn menu_screen_fits_at_80_by_24_and_shows_rows_and_selected_details() {
    let mut app = test_app_at(base_config(), chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    open_menu(&mut app, Instant::now());
    app.handle_key(key(KeyCode::Down));

    let rows = render(&app, 80, 24);
    let text = rows.join("\n");
    for expected in [
        "TODAY'S MENU",
        "Warm-up",
        "Adaptive transitions",
        "Purpose",
        "Goal",
        "Content",
        "Focus",
        "[Enter] Start",
    ] {
        assert!(text.contains(expected), "missing {expected:?}:\n{text}");
    }
    assert_eq!(rows.iter().filter(|row| row.contains('▶')).count(), 1, "{text}");
    assert_eq!(rows.iter().filter(|row| row.contains("[Enter] Start")).count(), 1, "{text}");
}

#[test]
fn benchmark_recommendation_uses_the_configured_series_duration() {
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let mut default_app = test_app_at(base_config(), date);
    open_menu(&mut default_app, Instant::now());
    let default_text = render(&default_app, 80, 24).join("\n");
    assert!(
        default_text.contains("about 5 min"),
        "the default v3 flow is about five minutes:\n{default_text}"
    );

    let mut v2_config = base_config();
    v2_config.bench.series = BenchSeries::V2;
    let mut v2_app = test_app_at(v2_config, date);
    open_menu(&mut v2_app, Instant::now());
    let v2_text = render(&v2_app, 80, 24).join("\n");
    assert!(v2_text.contains("about 4 min"), "an explicit v2 flow keeps its old duration:\n{v2_text}");
}

#[test]
fn selected_reason_is_complete_in_the_detail_and_not_truncated_in_the_step_row() {
    let mut app = test_app_at(base_config(), chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    open_menu(&mut app, Instant::now());
    app.handle_key(key(KeyCode::Down));
    let reason = app.daily_menu.as_ref().unwrap().steps[1].reason.clone();

    let rows = render(&app, 120, 40);
    let text = rows.join("\n");
    let compact = rows
        .iter()
        .map(|row| row.trim_matches('│'))
        .collect::<String>()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let expected = format!("Selected because {reason}")
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(compact.contains(&expected), "missing complete reason {reason:?}:\n{text}");

    let step_row = rows.iter().find(|row| row.contains("Adaptive transitions")).unwrap();
    assert!(!step_row.contains(&reason), "reason must be in the detail only:\n{text}");
    assert!(!step_row.contains('…'), "the step row should fit without truncating its reason:\n{text}");
}

#[test]
fn japanese_menu_detail_headings_share_one_display_column() {
    let mut config = base_config();
    config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    let mut app = test_app_at(config, chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    open_menu(&mut app, Instant::now());
    app.handle_key(key(KeyCode::Down));

    let rows = render(&app, 120, 40);
    let value_columns = [
        "訓練",
        "目的",
        "達成すること",
        "訓練の内容",
        "意識すること",
        "卒業の条件",
        "選んだ理由",
        "根拠の強さ",
    ]
    .map(|heading| {
        let row = rows
            .iter()
            .find(|row| {
                row.chars()
                    .filter(|character| !character.is_whitespace())
                    .collect::<String>()
                    .contains(heading)
            })
            .unwrap_or_else(|| panic!("missing {heading:?}:\n{}", rows.join("\n")));
        let value_column = row
            .chars()
            .enumerate()
            .filter(|(_, character)| !character.is_whitespace() && *character != '│')
            .nth(heading.chars().count())
            .map(|(column, _)| column)
            .unwrap_or_else(|| panic!("missing value after {heading:?}: {row}"));
        assert!(
            row.chars().take(value_column).all(|character| character != ':'),
            "detail headings no longer use colons: {row}"
        );
        value_column
    });

    assert!(
        value_columns.windows(2).all(|pair| pair[0] == pair[1]),
        "unaligned detail headings: {value_columns:?}\n{}",
        rows.join("\n")
    );
}

#[test]
fn menu_step_time_and_level_labels_are_localized_and_fixed_steps_omit_level() {
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();

    let mut english = test_app_at(base_config(), date);
    open_menu(&mut english, Instant::now());
    let english_fixed = render(&english, 80, 24);
    let english_fixed = english_fixed.iter().find(|row| row.contains("Warm-up")).unwrap();
    assert!(english_fixed.contains("1 min"), "{english_fixed}");
    assert!(!english_fixed.contains("Lv"), "{english_fixed}");
    english.handle_key(key(KeyCode::Down));
    let english_prescription = render(&english, 80, 24);
    let english_prescription = english_prescription.iter().find(|row| row.contains("Adaptive transitions")).unwrap();
    assert!(english_prescription.contains("Lv 1"), "{english_prescription}");

    let mut japanese_config = base_config();
    japanese_config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    let mut japanese = test_app_at(japanese_config, date);
    open_menu(&mut japanese, Instant::now());
    let japanese_fixed_title = japanese.daily_menu.as_ref().unwrap().steps[0].title.replace(' ', "");
    let japanese_fixed = render(&japanese, 80, 24).into_iter().map(|row| row.replace(' ', "")).collect::<Vec<_>>();
    let japanese_fixed = japanese_fixed.iter().find(|row| row.contains(&japanese_fixed_title)).unwrap();
    assert!(japanese_fixed.contains("1分"), "{japanese_fixed}");
    assert!(!japanese_fixed.contains("min"), "{japanese_fixed}");
    assert!(!japanese_fixed.contains("レベル"), "{japanese_fixed}");
    assert!(!japanese_fixed.contains("L–") && !japanese_fixed.contains("L-"), "{japanese_fixed}");
    japanese.handle_key(key(KeyCode::Down));
    let japanese_prescription_title = japanese.daily_menu.as_ref().unwrap().steps[1].title.replace(' ', "");
    let japanese_prescription = render(&japanese, 80, 24).into_iter().map(|row| row.replace(' ', "")).collect::<Vec<_>>();
    let japanese_prescription = japanese_prescription
        .iter()
        .find(|row| row.contains(&japanese_prescription_title))
        .unwrap();
    assert!(japanese_prescription.contains("レベル1"), "{japanese_prescription}");
    assert!(japanese_prescription.contains("分"), "{japanese_prescription}");
    assert!(!japanese_prescription.contains("min"), "{japanese_prescription}");
}

#[test]
fn menu_rows_show_practice_language_and_display_language_stays_independent() {
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let mut config = base_config();
    config.menu.languages = Some(vec![rs_typing_trainer::i18n::Lang::Ja]);
    let mut app = test_app_at(config, date);
    let now = Instant::now();
    open_menu(&mut app, now);

    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains("TODAY'S MENU"), "{text}");
    assert!(text.contains("1 Warm-up — Warm-up · 1 min · JA"), "{text}");
    assert!(!text.contains("今日のメニュー"), "{text}");
    assert_eq!(app.daily_menu.as_ref().unwrap().steps[0].language, rs_typing_trainer::i18n::Lang::Ja);
    assert!(app.daily_menu.as_ref().unwrap().steps[0].reason.starts_with("JA:"));

    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(10));
    assert_eq!(app.config.adaptive.lang, "ja");
    assert_eq!(app.config.mode.sentence.lang, "ja");
    assert_eq!(app.config.mode.phrase.lang, "ja");
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(20));
    app.on_tick_at(Duration::from_secs(3), now + Duration::from_secs(4)).unwrap();
    assert_eq!(app.screen, Screen::Playing);
    assert!(
        app.game.as_ref().unwrap().current_prompt.reading.is_some(),
        "Japanese menu step used a non-Japanese prompt"
    );
    let duration = app.config.session.duration_seconds;
    app.on_tick_at(Duration::from_secs(duration), now + Duration::from_secs(duration + 5))
        .unwrap();
    assert_eq!(app.screen, Screen::Result);
    assert_eq!(app.config.adaptive.lang, "en");
    assert_eq!(app.config.mode.sentence.lang, "en");
    assert_eq!(app.config.mode.phrase.lang, "en");
}

#[test]
fn japanese_interface_can_show_an_english_practice_menu() {
    let mut config = base_config();
    config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    config.menu.languages = Some(vec![rs_typing_trainer::i18n::Lang::En]);
    let mut app = test_app_at(config, chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    open_menu(&mut app, Instant::now());

    let text = render(&app, 80, 24).join("\n");
    let compact = text.chars().filter(|character| !character.is_whitespace()).collect::<String>();
    assert!(compact.contains("今日のメニュー"), "{text}");
    assert!(compact.contains("1ウォームアップ—ウォームアップ・1分・英語"), "{text}");
    assert!(!text.contains("TODAY'S MENU"), "{text}");
    assert!(app.daily_menu.as_ref().unwrap().steps[0].reason.starts_with("英語:"));
}

#[test]
fn japanese_ngram_menu_step_keeps_its_mode_and_uses_japanese_prompts() {
    let mut config = base_config();
    config.menu.languages = Some(vec![rs_typing_trainer::i18n::Lang::Ja]);
    let mut app = test_app_at(config, chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    let now = Instant::now();
    open_menu(&mut app, now);
    app.daily_menu.as_mut().unwrap().steps[0].mode = "ngram".to_owned();

    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(10));
    assert_eq!(app.config.mode.kind, ModeKind::Ngram);
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(20));
    app.on_tick_at(Duration::from_secs(3), now + Duration::from_secs(4)).unwrap();

    assert_eq!(app.screen, Screen::Playing);
    assert!(app.game.as_ref().unwrap().current_prompt.reading.is_some());
}

#[test]
fn changing_display_language_rebuilds_a_default_language_menu_on_next_open() {
    let mut app = test_app_at(base_config(), chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    open_menu(&mut app, Instant::now());
    assert_eq!(app.daily_menu.as_ref().unwrap().steps[0].language, rs_typing_trainer::i18n::Lang::En);
    app.handle_key(key(KeyCode::Esc));
    app.handle_key(key(KeyCode::Char('s')));
    for _ in 0..7 {
        app.handle_key(key(KeyCode::Down));
    }
    app.handle_key(key(KeyCode::Right));
    app.handle_key(key(KeyCode::Enter));
    open_menu(&mut app, Instant::now());

    assert_eq!(app.daily_menu.as_ref().unwrap().steps[0].language, rs_typing_trainer::i18n::Lang::Ja);
}

#[test]
fn menu_runs_steps_in_order_restores_settings_and_keeps_completion_marks() {
    let mut app = test_app_at(base_config(), chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    let now = Instant::now();
    open_menu(&mut app, now);

    finish_selected_step(&mut app, now + Duration::from_secs(1));
    assert_eq!(app.config.mode.kind, ModeKind::Random);
    assert_eq!(app.config.session.duration_seconds, 17);
    assert_eq!(app.config.session.preview_items, 2);
    assert!(app.menu_completed.contains(&0));

    let params: serde_json::Value = serde_json::from_str(&app.result_record.as_ref().unwrap().header.mode_params).unwrap();
    assert_eq!(params["menu_prescription_id"], "fixed.warmup");
    assert_eq!(params["menu_step"], 1);
    assert!(params["menu_run_id"].as_i64().is_some());
    assert!(
        serde_json::from_value::<SessionModeParams>(params).is_ok(),
        "H5 reader must accept the added keys"
    );

    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_secs(130));
    assert!(matches!(app.screen, Screen::Briefing));
    assert_eq!(app.menu_active_step, Some(1));
    assert_eq!(app.config.mode.kind, ModeKind::Adaptive);
    assert_eq!(app.config.adaptive.drill_ratio, 0.3);

    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_secs(131));
    app.on_tick_at(Duration::from_secs(3), now + Duration::from_secs(135)).unwrap();
    assert_eq!(app.screen, Screen::Playing);
    // MYTASK-3624: the first Esc of a menu step only asks for confirmation
    // (the earlier expectation left on the first Esc, with no confirmation).
    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_secs(136));
    assert_eq!(app.screen, Screen::Playing);
    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_millis(136_500));
    // §7: leaving a run with a finished step shows «summary so far» first.
    assert_eq!(app.screen, Screen::MenuSummary);
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_secs(137));
    assert_eq!(app.screen, Screen::Menu);
    assert_eq!(app.config.mode.kind, ModeKind::Random);
    assert_eq!(app.config.session.duration_seconds, 17);
    assert_eq!(app.config.session.preview_items, 2);
    assert_eq!(app.config.adaptive.drill_ratio, 0.8);
    assert_eq!(app.menu_completed.iter().copied().collect::<Vec<_>>(), vec![0]);
}

#[test]
fn completed_menu_steps_survive_reopening_and_next_day_rebuilds_the_plan() {
    let home = tempfile::TempDir::new().unwrap();
    let path = home.path().join("sessions.db");
    let mut config = base_config();
    config.storage.db_path = Some(path);
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let now = Instant::now();

    {
        let mut first = rs_typing_trainer::app::App::new_at(config.clone(), home.path().to_path_buf(), date);
        open_menu(&mut first, now);
        finish_selected_step(&mut first, now + Duration::from_secs(1));
        assert!(first.menu_completed.contains(&0));
    }

    let mut reopened = rs_typing_trainer::app::App::new_at(config, home.path().to_path_buf(), date);
    open_menu(&mut reopened, now + Duration::from_secs(130));
    assert!(reopened.menu_completed.contains(&0));
    assert_eq!(reopened.daily_menu.as_ref().unwrap().date, date);

    let tomorrow = date.succ_opt().unwrap();
    reopened
        .on_tick_at_date(Duration::ZERO, now + Duration::from_secs(131), tomorrow)
        .unwrap();
    reopened.handle_key_at(key(KeyCode::Esc), now + Duration::from_secs(132));
    open_menu(&mut reopened, now + Duration::from_secs(133));
    assert_eq!(reopened.daily_menu.as_ref().unwrap().date, tomorrow);
    assert!(reopened.menu_completed.is_empty());
}

#[test]
fn escape_from_a_menu_result_returns_to_the_menu_and_done_is_visible() {
    let mut config = base_config();
    config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    let mut app = test_app(config);
    let now = Instant::now();
    open_menu(&mut app, now);
    finish_selected_step(&mut app, now + Duration::from_secs(1));

    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_secs(130));
    // §7: «summary so far» comes first, then the menu.
    assert_eq!(app.screen, Screen::MenuSummary);
    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_secs(131));
    assert_eq!(app.screen, Screen::Menu);
    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains('済'), "{text}");
}

fn record_with_accuracy_gate(accuracy_met: bool) -> SessionRecord {
    let mut config = Config::default();
    config.gate.min_accuracy = 0.95;
    let mut session = Session::new(Duration::from_secs(1), Duration::ZERO, Item::exact("a"));
    session.activate(Duration::ZERO);
    if !accuracy_met {
        session.input_char(Duration::from_millis(100), "x");
    }
    session.input_char(Duration::from_millis(200), "a");
    session.tick(Duration::from_secs(1));
    SessionRecord::from_log(&config, session.into_log(), Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap())
}

#[test]
fn current_advance_evaluation_has_met_not_met_and_cannot_determine_outcomes() {
    let catalog = bundled_catalog().unwrap();
    let gate = &catalog.prescription("accuracy.gate").unwrap().levels[0].advance;
    assert_eq!(evaluate_current_advance(gate, &record_with_accuracy_gate(true)), AdvanceOutcome::Met);
    assert_eq!(evaluate_current_advance(gate, &record_with_accuracy_gate(false)), AdvanceOutcome::NotMet);

    let spelling = &catalog.prescription("japanese.spelling").unwrap().levels[0].advance;
    assert_eq!(
        evaluate_current_advance(spelling, &record_with_accuracy_gate(true)),
        AdvanceOutcome::CannotDetermine
    );
}

#[test]
fn menu_result_adds_the_graduation_condition_and_current_outcome_line() {
    let mut app = test_app(base_config());
    let now = Instant::now();
    open_menu(&mut app, now);
    app.handle_key(key(KeyCode::Down));
    finish_selected_step(&mut app, now + Duration::from_secs(1));

    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains("Today's focus"), "{text}");
    assert!(text.contains("Graduation condition:"), "{text}");
    assert!(text.contains("This session: cannot determine"), "{text}");
    assert!(text.contains("[Enter] Next step"), "{text}");

    app.daily_menu.as_mut().unwrap().steps[1].advance_condition.as_mut().unwrap().sessions = 3;
    app.menu_step_outcome = Some(AdvanceOutcome::Met);
    app.menu_step_progress = Some(rs_typing_trainer::practice::menu::ProgressUpdate {
        outcome: AdvanceOutcome::Met,
        consecutive: 2,
        required: 3,
        level_after: 1,
        graduation: None,
    });
    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains("This session: met 2/3"), "{text}");
}

#[test]
fn menu_review_keeps_the_full_graduation_condition_and_combines_the_next_tip() {
    let mut config = base_config();
    config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    let mut app = test_app_at(config, chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    let now = Instant::now();
    open_menu(&mut app, now);
    app.handle_key(key(KeyCode::Down));
    let step = app.daily_menu.as_ref().unwrap().steps[1].clone();
    let tip = rs_typing_trainer::practice::briefing::resolve_menu_step(&step).unwrap().tips[0]
        .text(rs_typing_trainer::i18n::Lang::Ja)
        .to_owned();
    finish_selected_step(&mut app, now + Duration::from_secs(1));
    app.handle_key(key(KeyCode::Char('d')));
    assert_eq!(app.screen, Screen::Review);

    let rows = render(&app, 120, 40);
    let compact = rows
        .join("")
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '│')
        .collect::<String>();
    let condition = format!("卒業の条件:{}—この回:", step.advance)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let next = format!("次回:{tip}")
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    assert!(
        compact.contains(&condition),
        "missing full graduation line {condition:?}:\n{}",
        rows.join("\n")
    );
    assert!(compact.contains(&next), "missing combined next action {next:?}:\n{}", rows.join("\n"));
}

#[test]
fn menu_result_localizes_all_three_current_outcomes() {
    let mut app = test_app(base_config());
    let now = Instant::now();
    open_menu(&mut app, now);
    app.handle_key(key(KeyCode::Down));
    finish_selected_step(&mut app, now + Duration::from_secs(1));

    for (outcome, expected) in [
        (AdvanceOutcome::Met, "This session: met"),
        (AdvanceOutcome::NotMet, "This session: not met"),
        (AdvanceOutcome::CannotDetermine, "This session: cannot determine"),
    ] {
        app.menu_step_outcome = Some(outcome);
        let text = render(&app, 80, 24).join("\n");
        assert!(text.contains(expected), "missing {expected:?}:\n{text}");
    }
}

fn catalog_step(id: &str, role: rs_typing_trainer::practice::menu::MenuRole) -> rs_typing_trainer::practice::menu::MenuStep {
    let prescription = bundled_catalog().unwrap().prescription(id).unwrap();
    let level = &prescription.levels[0];
    rs_typing_trainer::practice::menu::MenuStep {
        role,
        language: rs_typing_trainer::i18n::Lang::En,
        prescription_id: id.to_owned(),
        title: prescription.title.text(rs_typing_trainer::i18n::Lang::En).to_owned(),
        level: Some(1),
        mode: level.mode.clone(),
        minutes: level.minutes,
        reason: "-".to_owned(),
        focus: level.focus.text(rs_typing_trainer::i18n::Lang::En).to_owned(),
        advance: level.advance.note.text(rs_typing_trainer::i18n::Lang::En).to_owned(),
        advance_condition: Some(level.advance.clone()),
        evidence: None,
        evidence_note: None,
        settings: level.settings.clone(),
    }
}

fn play_step(app: &mut rs_typing_trainer::app::App, index: usize, now: Instant) {
    app.menu_selected = index;
    finish_selected_step(app, now);
}

fn back_to_menu(app: &mut rs_typing_trainer::app::App, now: Instant) {
    app.handle_key_at(key(KeyCode::Esc), now);
    // §7: a run with a finished step shows its summary before the menu.
    assert_eq!(app.screen, Screen::MenuSummary);
    app.handle_key_at(key(KeyCode::Esc), now);
    assert_eq!(app.screen, Screen::Menu);
}

#[test]
fn step_sourced_conditions_are_judged_by_the_step_and_check_sourced_ones_by_the_check() {
    use rs_typing_trainer::practice::menu::MenuRole;
    use rs_typing_trainer::practice::menu::progress::JudgmentDeferral;

    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let mut app = test_app_at(base_config(), date);
    let path = app.config.storage.db_path.clone().unwrap();
    let now = Instant::now();
    open_menu(&mut app, now);
    {
        let menu = app.daily_menu.as_mut().unwrap();
        let check = menu.steps.iter().find(|step| step.role == MenuRole::Check).unwrap().clone();
        let mut check = check;
        check.language = rs_typing_trainer::i18n::Lang::En;
        menu.steps = vec![
            catalog_step("accuracy.gate", MenuRole::PrimaryA),
            catalog_step("preview.wide", MenuRole::PrimaryB),
            check,
        ];
    }

    // accuracy.gate: advance.source = "step" → judged when its own step ends.
    play_step(&mut app, 0, now + Duration::from_secs(1));
    let gate = app.menu_step_progress.expect("judged by its own step");
    assert_ne!(gate.outcome, AdvanceOutcome::CannotDetermine);
    assert_eq!(gate.required, 3);
    assert_eq!(app.menu_step_deferral, None);
    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains(&format!("{}/3", gate.consecutive)), "{text}");
    let run = app.menu_run_id.unwrap();
    assert_eq!(
        rs_typing_trainer::record::db::load_menu_steps(&path, run).unwrap()[0].advance_met,
        Some(gate.outcome == AdvanceOutcome::Met)
    );
    back_to_menu(&mut app, now + Duration::from_secs(400));

    // preview.wide: advance.source = "check" → waits for the check step.
    play_step(&mut app, 1, now + Duration::from_secs(401));
    assert_eq!(app.menu_step_progress, None);
    assert_eq!(app.menu_step_deferral, Some(JudgmentDeferral::AwaitingCheck));
    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains("judged after the check step"), "{text}");
    assert_eq!(
        rs_typing_trainer::record::db::load_menu_progress(&path, "qwerty", "en", "preview.wide")
            .unwrap()
            .unwrap()
            .pair_judged_run,
        None
    );
    back_to_menu(&mut app, now + Duration::from_secs(800));

    play_step(&mut app, 2, now + Duration::from_secs(801));
    let judged = app
        .menu_step_others
        .iter()
        .find(|judgment| judgment.prescription_id == "preview.wide")
        .expect("the check step judges the check-sourced prescription");
    assert!(judged.progress.is_some());
    assert!(
        app.menu_step_others
            .iter()
            .filter(|judgment| judgment.prescription_id == "accuracy.gate")
            .all(|judgment| judgment.progress.is_none()),
        "a step-sourced condition is not judged again by the check"
    );
    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains("Judged with this check:"), "{text}");
    assert_eq!(
        rs_typing_trainer::record::db::load_menu_progress(&path, "qwerty", "en", "preview.wide")
            .unwrap()
            .unwrap()
            .pair_judged_run,
        Some(run)
    );
}

#[test]
fn two_language_introductory_menu_keeps_done_marks_and_one_run_after_reopening() {
    use rs_typing_trainer::i18n::Lang;

    let home = tempfile::TempDir::new().unwrap();
    let path = home.path().join("sessions.db");
    let mut config = base_config();
    config.storage.db_path = Some(path.clone());
    config.menu.languages = Some(vec![Lang::En, Lang::Ja]);
    config.menu.minutes = 10;
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let now = Instant::now();
    {
        let mut first = rs_typing_trainer::app::App::new_at(config.clone(), home.path().to_path_buf(), date);
        open_menu(&mut first, now);
        assert!(first.daily_menu.as_ref().unwrap().introductory);
        finish_selected_step(&mut first, now + Duration::from_secs(1));
    }
    let mut reopened = rs_typing_trainer::app::App::new_at(config, home.path().to_path_buf(), date);
    open_menu(&mut reopened, now + Duration::from_secs(200));
    assert!(reopened.menu_completed.contains(&0), "done mark lost after reopening");
    play_step(&mut reopened, 1, now + Duration::from_secs(201));

    let connection = rusqlite::Connection::open(&path).unwrap();
    let runs = connection
        .prepare("SELECT lang FROM menu_runs")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(runs, vec!["en,ja".to_owned()]);
}

#[test]
fn graduation_and_deferred_judgments_are_spelled_out_on_the_result() {
    use rs_typing_trainer::practice::menu::progress::JudgmentDeferral;
    use rs_typing_trainer::practice::menu::{Graduation, ProgressUpdate};

    let mut config = base_config();
    config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    let mut app = test_app(config);
    let now = Instant::now();
    open_menu(&mut app, now);
    app.handle_key(key(KeyCode::Down));
    finish_selected_step(&mut app, now + Duration::from_secs(1));

    let update = |graduation| ProgressUpdate {
        outcome: AdvanceOutcome::Met,
        consecutive: 0,
        required: 3,
        level_after: 2,
        graduation,
    };
    app.menu_step_outcome = Some(AdvanceOutcome::Met);
    app.menu_step_progress = Some(update(Some(Graduation::Level(2))));
    let text = compact(&render(&app, 80, 24));
    assert!(text.contains("卒業→レベル2"), "{text}");
    assert!(!text.contains("0/3"), "{text}");

    app.menu_step_progress = Some(update(Some(Graduation::Maintenance)));
    let text = compact(&render(&app, 80, 24));
    assert!(text.contains("卒業→維持"), "{text}");

    app.menu_step_progress = None;
    app.menu_step_deferral = Some(JudgmentDeferral::CheckLanguage(rs_typing_trainer::i18n::Lang::Ja));
    let text = compact(&render(&app, 100, 24));
    assert!(text.contains("今日の確認は日本語なので判定は次回"), "{text}");
}

fn compact(rows: &[String]) -> String {
    rows.join("").chars().filter(|character| !character.is_whitespace()).collect()
}

#[test]
fn wide_menu_result_line_names_the_step_position_and_level() {
    let mut app = test_app(base_config());
    let now = Instant::now();
    open_menu(&mut app, now);
    app.handle_key(key(KeyCode::Down));
    finish_selected_step(&mut app, now + Duration::from_secs(1));
    let total = app.daily_menu.as_ref().unwrap().steps.len();
    let title = app.daily_menu.as_ref().unwrap().steps[1].title.clone();

    // §7.2: «Menu 2/5 <prescription> ① — graduation condition …».
    let wide = render(&app, 160, 24).join("\n");
    assert!(wide.contains(&format!("Menu 2/{total} {title} ① — Graduation condition:")), "{wide}");
    // At 80 columns the condition and this session's outcome keep priority.
    let narrow = render(&app, 80, 24).join("\n");
    assert!(narrow.contains("This session: cannot determine"), "{narrow}");
}

// ---------------------------------------------------------------------------
// MYTASK-3624: Esc during a menu step asks for confirmation
// ---------------------------------------------------------------------------

fn start_selected_step(app: &mut rs_typing_trainer::app::App, now: Instant) {
    app.handle_key_at(key(KeyCode::Enter), now);
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(10));
    app.on_tick_at(Duration::from_secs(3), now + Duration::from_secs(4)).unwrap();
    assert_eq!(app.screen, Screen::Playing);
}

#[test]
fn esc_during_a_menu_step_asks_once_and_a_second_esc_within_the_window_stops_without_recording() {
    let mut config = base_config();
    config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    let mut app = test_app_at(config, chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    let now = Instant::now();
    open_menu(&mut app, now);
    start_selected_step(&mut app, now);

    let first = now + Duration::from_secs(5);
    app.handle_key_at(key(KeyCode::Esc), first);
    assert_eq!(app.screen, Screen::Playing, "the first Esc only asks");
    assert!(app.abort_confirmation_active());
    let text = render(&app, 100, 24).join("\n").replace(' ', "");
    assert!(text.contains("もう一度Escでやめる（この段は記録しません）"), "{text}");

    // After the confirmation window the next Esc asks again.
    let late = first + Duration::from_secs(3);
    app.on_tick_at(Duration::ZERO, late).unwrap();
    app.handle_key_at(key(KeyCode::Esc), late);
    assert_eq!(app.screen, Screen::Playing);

    app.handle_key_at(key(KeyCode::Esc), late + Duration::from_millis(500));
    // Nothing was finished, so the menu (not the summary) comes back.
    assert_eq!(app.screen, Screen::Menu);
    assert!(app.menu_completed.is_empty(), "the stopped step is not recorded");
    assert_eq!(app.menu_active_step, None);
    assert_eq!(app.config.mode.kind, ModeKind::Random, "the menu step settings are undone");
}

#[test]
fn esc_during_a_menu_countdown_also_asks_for_confirmation() {
    let mut app = test_app_at(base_config(), chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    let now = Instant::now();
    open_menu(&mut app, now);
    app.handle_key_at(key(KeyCode::Enter), now);
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(10));
    assert!(matches!(app.screen, Screen::Countdown { .. }));

    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_millis(100));
    assert!(matches!(app.screen, Screen::Countdown { .. }));
    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_millis(200));
    assert_eq!(app.screen, Screen::Menu);
}

#[test]
fn esc_outside_the_menu_keeps_the_existing_confirmation_text() {
    let mut app = test_app(base_config());
    let now = Instant::now();
    app.handle_key_at(key(KeyCode::Char(' ')), now);
    assert_eq!(app.screen, Screen::ModeSelect);
    app.handle_key_at(key(KeyCode::Enter), now);
    assert_eq!(app.screen, Screen::Briefing);
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(10));
    app.on_tick_at(Duration::from_secs(3), now + Duration::from_secs(4)).unwrap();
    assert_eq!(app.screen, Screen::Playing);
    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_secs(5));
    let text = render(&app, 100, 24).join("\n");
    assert!(text.contains("Press Esc again to quit"), "{text}");
    assert!(!text.contains("not recorded"), "{text}");
    app.handle_key_at(key(KeyCode::Esc), now + Duration::from_millis(5_500));
    assert_eq!(app.screen, Screen::Title);
}

// ---------------------------------------------------------------------------
// MYTASK-3619: the menu shows the actual total; rhythm uses the level ratio
// ---------------------------------------------------------------------------

#[test]
fn menu_shows_the_actual_total_minutes() {
    let mut app = test_app_at(base_config(), chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    open_menu(&mut app, Instant::now());
    // MYTASK-3629: the first transition step is 5 minutes now (1 + 5 + 4 + 3
    // + 2); shortening it makes the actual total differ from the setting.
    app.daily_menu.as_mut().unwrap().steps[1].minutes = 4;
    let total = app.daily_menu.as_ref().unwrap().total_minutes();
    assert_ne!(total, 15);
    let text = render(&app, 80, 24).join("\n");
    assert!(text.contains(&format!("{total} min (set: 15)")), "{text}");
}

fn save_iki_history(path: &std::path::Path, interval_ms: u64) {
    let config = Config::default();
    let mut session = Session::new(Duration::from_secs(10), Duration::ZERO, Item::exact("abcdefghij"));
    session.activate(Duration::ZERO);
    for (index, character) in "abcdefghij".chars().enumerate() {
        session.input_char(Duration::from_millis(100 + index as u64 * interval_ms), &character.to_string());
    }
    session.tick(Duration::from_secs(10));
    let record = SessionRecord::from_log(&config, session.into_log(), Utc.with_ymd_and_hms(2026, 11, 17, 8, 0, 0).unwrap());
    assert!(record.header.iki_median_ms > 0.0);
    rs_typing_trainer::record::db::save(path, &record).unwrap();
}

/// Design 02 §3.6.3: the levels of `rhythm.metronome` set how often the
/// review row is shown (① every word, ② stalled words only, ③ never), and
/// every level keeps the rhythm practice measuring. Outside the menu the
/// configured `rhythm.review` stays.
#[test]
fn rhythm_menu_levels_set_the_review_and_free_play_keeps_the_configured_one() {
    use rs_typing_trainer::config::RhythmReview;

    let mut config = base_config();
    config.rhythm.review = RhythmReview::Stalls;
    let mut app = test_app_at(config, chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap());
    let path = app.config.storage.db_path.clone().unwrap();
    save_iki_history(&path, 200);
    let now = Instant::now();
    open_menu(&mut app, now);
    let catalog = bundled_catalog().unwrap();
    let expected = [
        ("rhythm", RhythmReview::Every),
        ("rhythm", RhythmReview::Stalls),
        ("words", RhythmReview::Off),
    ];
    for (level, (mode, review)) in expected.into_iter().enumerate() {
        let row = &catalog.prescription("rhythm.metronome").unwrap().levels[level];
        assert_eq!(row.mode, mode, "level {}", level + 1);
        assert!(!row.settings.contains_key("pacer.ratio"), "level {}", level + 1);
        let step = &mut app.daily_menu.as_mut().unwrap().steps[1];
        step.prescription_id = "rhythm.metronome".to_owned();
        step.level = Some(level as u8 + 1);
        step.mode = row.mode.clone();
        step.settings = row.settings.clone();
        app.menu_selected = 1;
        let at = now + Duration::from_secs(10 * (level as u64 + 1));
        start_selected_step(&mut app, at);
        assert_eq!(app.config.rhythm.review, review, "level {}", level + 1);
        assert!(app.rhythm_live.is_some(), "level {} measures the rhythm", level + 1);
        app.handle_key_at(key(KeyCode::Esc), at + Duration::from_secs(5));
        app.handle_key_at(key(KeyCode::Esc), at + Duration::from_millis(5_100));
        assert_eq!(app.screen, Screen::Menu);
    }

    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.screen, Screen::Title);
    app.config.mode.kind = ModeKind::Rhythm;
    let later = now + Duration::from_secs(60);
    app.handle_key_at(key(KeyCode::Char(' ')), later);
    assert_eq!(app.screen, Screen::ModeSelect);
    app.handle_key_at(key(KeyCode::Enter), later);
    assert_eq!(app.screen, Screen::Briefing);
    app.handle_key_at(key(KeyCode::Enter), later + Duration::from_millis(10));
    app.on_tick_at(Duration::from_secs(3), later + Duration::from_secs(4)).unwrap();
    assert_eq!(app.screen, Screen::Playing);
    assert_eq!(app.config.rhythm.review, RhythmReview::Stalls, "the configured review outside the menu");
    assert!(app.rhythm_live.is_some());
}

/// MYTASK-3628: a Japanese warm-up (`words` step fed Japanese words) draws the
/// surface / kana / romaji rows and offers the F2 reading report, the same as
/// the stand-alone romaji mode, instead of the English letter-spaced word.
#[test]
fn japanese_warm_up_step_shows_surface_kana_and_romaji_rows() {
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let mut config = base_config();
    config.general.lang = rs_typing_trainer::i18n::Lang::Ja;
    config.menu.languages = Some(vec![rs_typing_trainer::i18n::Lang::Ja]);
    config.display.prompt_style = "normal".to_owned();
    let mut app = test_app_at(config, date);
    let now = Instant::now();
    open_menu(&mut app, now);
    assert_eq!(app.daily_menu.as_ref().unwrap().steps[0].mode, "words");

    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(10));
    app.handle_key_at(key(KeyCode::Enter), now + Duration::from_millis(20));
    app.on_tick_at(Duration::from_secs(3), now + Duration::from_secs(4)).unwrap();
    assert_eq!(app.screen, Screen::Playing);
    assert_eq!(app.config.mode.kind, ModeKind::Words);
    let game = app.game.as_ref().unwrap();
    let reading = game.current_prompt.reading.clone().expect("Japanese prompt");
    let surface = game.current_prompt.text.clone();

    let rows = render(&app, 80, 24);
    let text = rows.join("\n");
    // Wide characters are followed by a blank cell in the test buffer.
    let compact = text.replace(' ', "");
    for label in ["表記", "かな", "ローマ字", "[Ctrl+R/F2]読みが違う"] {
        assert!(compact.contains(label), "missing {label:?}:\n{text}");
    }
    assert!(compact.contains(&format!("表記{surface}")), "surface {surface:?} not shown:\n{text}");
    assert!(compact.contains(&format!("かな{reading}")), "kana {reading:?} not shown:\n{text}");
}
