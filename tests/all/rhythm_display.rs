//! Design 02 §3.6.2: the rhythm practice on screen — the review row of the
//! last word where the pendulum was, the stall marks above running text,
//! the live band of the rhythm goal, the result screen and the optional
//! live stall of the cursor. No metronome is left.

use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rs_typing_trainer::app::{App, Screen};
use rs_typing_trainer::config::{Config, DrillCell, DrillSkill, PromptUnit, RhythmReview};
use rs_typing_trainer::i18n::Lang;
use rs_typing_trainer::ui;

use crate::common::{TestApp, test_app};
use crate::rhythm::{record, word};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn config(lang: Lang, review: RhythmReview) -> Config {
    let mut config = Config::default();
    config.general.lang = lang;
    config.ui.animation_enabled = false;
    config.session.result_input_delay_ms = 0;
    config.keyboard.show = "hidden".to_owned();
    config.display.prompt_style = "normal".to_owned();
    config.rhythm.review = review;
    config
}

/// Ten earlier sessions of each language with 100 ms within-word intervals:
/// the baseline is 100 ms.
fn save_history(app: &App) {
    let path = app.config.storage.db_path.clone().unwrap();
    for minute in 0..10 {
        rs_typing_trainer::record::db::save(&path, &record(&[word("abcdefg", &[100; 6])], None, minute)).unwrap();
        rs_typing_trainer::record::db::save(&path, &record(&[word("abcdefg", &[100; 6])], Some("かさ"), minute + 20)).unwrap();
    }
}

/// Start the table cell `skill × unit` in `practice`, with the baseline of
/// [`save_history`] when `history`.
fn start(config: Config, unit: PromptUnit, practice: Lang, history: bool) -> (TestApp, Instant) {
    let mut app = test_app(config);
    if history {
        save_history(&app);
    }
    let now = Instant::now();
    app.handle_key_at(key(KeyCode::Enter), now);
    assert_eq!(app.screen, Screen::ModeSelect);
    app.drill_cell = DrillCell::new(DrillSkill::Rhythm, unit);
    if app.practice_lang != practice {
        app.handle_key_at(key(KeyCode::Char('L')), now);
    }
    app.handle_key_at(key(KeyCode::Enter), now);
    crate::common::accept_briefing(&mut app, now);
    assert!(matches!(app.screen, Screen::Countdown { .. }));
    app.on_tick_at(Duration::from_secs(3), now).unwrap();
    app.on_tick_at(Duration::from_millis(1), now).unwrap();
    assert_eq!(app.screen, Screen::Playing);
    (app, now)
}

/// Type the prompt being shown, `gap(i)` ms before its character `i` (the
/// first after 300 ms), then let the next prompt come in.
fn type_prompt(app: &mut App, mut now: Instant, gap: impl Fn(usize) -> u64) -> Instant {
    let target = app.game.as_ref().unwrap().current_prompt.target.clone();
    for (index, character) in target.chars().enumerate() {
        now += Duration::from_millis(if index == 0 { 300 } else { gap(index) });
        app.handle_key_at(key(KeyCode::Char(character)), now);
        if app.screen != Screen::Playing {
            return now;
        }
    }
    now += Duration::from_millis(300);
    app.on_tick_at(Duration::from_millis(300), now).unwrap();
    now
}

/// 100 ms between letters, 300 ms (three times the baseline) before the
/// third letter.
fn one_stall(index: usize) -> u64 {
    if index == 2 { 300 } else { 100 }
}

fn render(app: &App, width: u16, height: u16) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| ui::render(frame, app)).unwrap();
    terminal
}

fn rows(app: &App, width: u16, height: u16) -> Vec<String> {
    let terminal = render(app, width, height);
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect::<String>())
        .collect()
}

/// The screen without spaces (full-width characters are followed by an
/// empty cell).
fn compact(rows: &[String]) -> String {
    rows.join("\n").chars().filter(|character| *character != ' ').collect()
}

/// The review row (letters and note) and the bar row under it.
fn review_rows(rows: &[String]) -> Option<(String, String)> {
    let index = rows
        .iter()
        .position(|row| row.contains('→') && row.contains("ms") && !row.contains("CV"))?;
    Some((rows[index].clone(), rows[index + 1].clone()))
}

#[test]
fn the_review_row_shows_the_last_word_with_a_bar_under_each_gap() {
    let (mut app, now) = start(config(Lang::Ja, RhythmReview::Every), PromptUnit::Word, Lang::En, true);
    let before = compact(&rows(&app, 80, 24));
    assert!(before.contains("語を打ち終えると"), "{before}");
    assert!(!before.contains("BPM") && !before.contains('●'), "{before}");
    let typed = app.game.as_ref().unwrap().current_prompt.target.clone();
    type_prompt(&mut app, now, one_stall);
    let screen = rows(&app, 80, 24);
    let (letters, bars) = review_rows(&screen).unwrap_or_else(|| panic!("{}", screen.join("\n")));
    let spaced = typed.chars().map(String::from).collect::<Vec<_>>().join(" ");
    assert!(letters.contains(&spaced), "{letters:?} {spaced:?}");
    let chars = typed.chars().collect::<Vec<_>>();
    if chars.len() >= 3 {
        assert!(
            compact(std::slice::from_ref(&letters)).contains(&format!("{}→{}300ms（×3.0）", chars[1], chars[2])),
            "{letters:?}"
        );
    }
    // One bar under each gap, right under the space between its letters.
    let start = letters[..letters.find(&spaced).unwrap()].chars().count();
    let bar_columns = bars
        .chars()
        .enumerate()
        .filter(|(_, character)| rs_typing_trainer::practice::rhythm::BAR_LEVELS.contains(character))
        .map(|(column, _)| column)
        .collect::<Vec<_>>();
    let expected = (0..chars.len() - 1).map(|gap| start + 2 * gap + 1).collect::<Vec<_>>();
    assert_eq!(bar_columns, expected, "\n{letters}\n{bars}");
    // The bar of the stall is full height (3.0 > 2.5 times the baseline).
    if chars.len() >= 3 {
        assert_eq!(bars.chars().nth(start + 3), Some('█'), "\n{letters}\n{bars}");
    }
}

#[test]
fn stalls_review_shows_only_words_with_a_stall_and_off_shows_no_row() {
    let (mut app, now) = start(config(Lang::En, RhythmReview::Stalls), PromptUnit::Word, Lang::En, true);
    let now = type_prompt(&mut app, now, |_| 100);
    assert!(review_rows(&rows(&app, 80, 24)).is_none(), "an even word gets no review row");
    type_prompt(&mut app, now, one_stall);
    if app.rhythm_live.as_ref().unwrap().snapshot.review_word().unwrap().chars.len() >= 3 {
        assert!(review_rows(&rows(&app, 80, 24)).is_some(), "{}", rows(&app, 80, 24).join("\n"));
    }

    let (mut off, now) = start(config(Lang::En, RhythmReview::Off), PromptUnit::Word, Lang::En, true);
    let before = rows(&off, 80, 24).join("\n");
    assert!(!before.contains("appear here"), "{before}");
    type_prompt(&mut off, now, one_stall);
    assert!(review_rows(&rows(&off, 80, 24)).is_none());
    assert!(!ui::playing::rhythm_review_shown(&off));
}

#[test]
fn without_a_history_the_row_waits_for_eight_intervals() {
    let (mut app, mut now) = start(config(Lang::En, RhythmReview::Every), PromptUnit::Word, Lang::En, false);
    now = type_prompt(&mut app, now, |_| 100);
    let snapshot = &app.rhythm_live.as_ref().unwrap().snapshot;
    if snapshot.intervals.len() < 8 {
        let screen = rows(&app, 80, 24);
        let text = screen.join("\n");
        assert!(text.contains("measuring your baseline"), "{text}");
        let index = screen.iter().position(|row| row.contains("measuring your baseline")).unwrap();
        assert!(
            !screen[index + 1]
                .chars()
                .any(|character| rs_typing_trainer::practice::rhythm::BAR_LEVELS.contains(&character)),
            "no bar before the baseline:\n{text}"
        );
    }
    while app.rhythm_live.as_ref().unwrap().snapshot.intervals.len() < 8 {
        now = type_prompt(&mut app, now, |_| 100);
    }
    let baseline = app.rhythm_live.as_ref().unwrap().snapshot.baseline.unwrap();
    assert_eq!(baseline.source, rs_typing_trainer::practice::rhythm::BaselineSource::Session);
    assert_eq!(baseline.ms, 100.0);
}

#[test]
fn a_japanese_word_puts_its_kana_before_the_romaji() {
    let (mut app, now) = start(config(Lang::Ja, RhythmReview::Every), PromptUnit::Word, Lang::Ja, true);
    let reading = app.game.as_ref().unwrap().current_prompt.reading.clone().expect("a Japanese word");
    let romaji = app.game.as_ref().unwrap().current_prompt.target.clone();
    type_prompt(&mut app, now, one_stall);
    assert_eq!(app.rhythm_live.as_ref().unwrap().snapshot.baseline_ms(), Some(100.0));
    let screen = rows(&app, 80, 24);
    let (letters, _) = review_rows(&screen).unwrap_or_else(|| panic!("{}", screen.join("\n")));
    // Full-width kana take two cells each (the second is empty).
    let compact = letters.replace(' ', "");
    assert!(compact.contains(&reading.replace(' ', "")), "{letters:?}");
    assert!(compact.contains(&romaji.chars().take(3).collect::<String>()), "{letters:?}");
}

#[test]
fn a_narrow_screen_keeps_the_review_row_inside() {
    let (mut app, now) = start(config(Lang::Ja, RhythmReview::Every), PromptUnit::Word, Lang::En, true);
    type_prompt(&mut app, now, one_stall);
    for width in [24_u16, 30, 40] {
        let theme = ui::theme::Theme::default();
        let lines = ui::playing::rhythm_review_lines(&app, &theme, usize::from(width - 2));
        for line in lines {
            assert!(line.width() <= usize::from(width - 2), "{width}: {line:?}");
        }
        let _ = rows(&app, width, 24);
    }
}

#[test]
fn running_text_marks_the_character_after_a_stall() {
    // The sentence is drawn at random; take one whose first word has at
    // least three letters.
    let (mut app, now, target) = (0..100)
        .find_map(|_| {
            let (app, now) = start(config(Lang::En, RhythmReview::Every), PromptUnit::Sentence, Lang::En, true);
            let target = app.game.as_ref().unwrap().current_prompt.target.clone();
            (target.split(' ').next().unwrap().chars().count() >= 3).then_some((app, now, target))
        })
        .expect("a sentence whose first word has three letters");
    assert!(!ui::playing::rhythm_review_shown(&app), "running text has no review row");
    // Type the first word with a stall before its third letter, then stop.
    let first = target.split(' ').next().unwrap().chars().count();
    let mut at = now;
    for (index, character) in target.chars().take(first).enumerate() {
        at += Duration::from_millis(if index == 0 { 300 } else { one_stall(index) });
        app.handle_key_at(key(KeyCode::Char(character)), at);
    }
    let screen = rows(&app, 100, 30);
    let text = screen.join("\n");
    let marker = screen.iter().position(|row| row.contains('▼')).unwrap_or_else(|| panic!("{text}"));
    // The mark is right above the third character of the text.
    let line = &screen[marker + 1];
    let column = screen[marker].chars().position(|character| character == '▼').unwrap();
    let third = target.chars().nth(2).unwrap();
    assert_eq!(line.chars().nth(column), Some(third), "\n{}\n{line}", screen[marker]);
}

#[test]
fn the_live_stall_colours_the_cursor_inside_a_word() {
    let mut config = config(Lang::En, RhythmReview::Every);
    config.rhythm.live_stall = true;
    let (mut app, now) = start(config, PromptUnit::Word, Lang::En, true);
    let target = app.game.as_ref().unwrap().current_prompt.target.clone();
    assert!(target.chars().count() >= 3, "{target}");
    let mut at = now;
    for character in target.chars().take(2) {
        at += Duration::from_millis(100);
        app.handle_key_at(key(KeyCode::Char(character)), at);
    }
    let warning = ui::theme::Theme::from_name(&app.config.ui.theme).warning;
    let cursor_background = |app: &App| {
        let terminal = render(app, 80, 24);
        let buffer = terminal.backend().buffer();
        buffer.content().iter().any(|cell| cell.bg == warning)
    };
    app.on_tick_at(Duration::from_millis(1), at + Duration::from_millis(100)).unwrap();
    assert!(!cursor_background(&app), "not yet: 100 ms < 150 ms");
    app.on_tick_at(Duration::from_millis(1), at + Duration::from_millis(200)).unwrap();
    assert!(cursor_background(&app), "1.5 times the baseline has passed");

    // Off by default.
    let (mut plain, now) = start(self::config(Lang::En, RhythmReview::Every), PromptUnit::Word, Lang::En, true);
    let target = plain.game.as_ref().unwrap().current_prompt.target.clone();
    let mut at = now;
    for character in target.chars().take(2) {
        at += Duration::from_millis(100);
        plain.handle_key_at(key(KeyCode::Char(character)), at);
    }
    plain.on_tick_at(Duration::from_millis(1), at + Duration::from_millis(400)).unwrap();
    assert!(!cursor_background(&plain));
}

#[test]
fn the_band_of_the_rhythm_goal_has_gaps_between_words_and_a_fixed_scale() {
    let (mut app, mut now) = start(config(Lang::Ja, RhythmReview::Every), PromptUnit::Word, Lang::En, true);
    for _ in 0..3 {
        now = type_prompt(&mut app, now, |_| 100);
    }
    let screen = rows(&app, 100, 30);
    let band = screen
        .iter()
        .find(|row| compact(&[(*row).clone()]).contains("直近の間隔"))
        .unwrap()
        .clone();
    let label_end = band.find('隔').unwrap() + '隔'.len_utf8();
    let after = band[label_end..]
        .trim_matches(|character: char| character == ' ' || character == '│')
        .to_owned();
    // Every interval equals the baseline: the same bar everywhere (no
    // rescaling to the session), with a gap between words.
    let bar = rs_typing_trainer::practice::rhythm::bar_char(100.0, 100.0);
    assert!(after.chars().all(|character| character == bar || character == ' '), "{band:?}");
    assert!(after.contains(' '), "{band:?}");
}

#[test]
fn the_result_of_the_rhythm_goal_lists_the_stalls_and_the_time_series() {
    let (mut app, mut now) = start(config(Lang::Ja, RhythmReview::Every), PromptUnit::Word, Lang::En, true);
    for _ in 0..4 {
        now = type_prompt(&mut app, now, one_stall);
    }
    let end = now + Duration::from_secs(app.config.session.duration_seconds + 1);
    app.on_tick_at(Duration::from_secs(1), end).unwrap();
    assert_eq!(app.screen, Screen::Result);
    let screen = rows(&app, 100, 40);
    let text = compact(&screen);
    for expected in ["詰まった遷移", "間隔の時系列", "基準間隔100ms", "間隔の分布"] {
        assert!(text.contains(expected), "missing {expected}:\n{}", screen.join("\n"));
    }
    assert!(text.contains("1回300ms"), "{}", screen.join("\n"));
    assert!(!text.contains("拍"), "{}", screen.join("\n"));
}

#[test]
fn a_rhythm_session_without_the_goal_shows_them_in_place_of_the_reaction_times() {
    let (mut app, mut now) = start(config(Lang::Ja, RhythmReview::Every), PromptUnit::Word, Lang::En, true);
    app.menu_live_goal = None;
    for _ in 0..4 {
        now = type_prompt(&mut app, now, one_stall);
    }
    let end = now + Duration::from_secs(app.config.session.duration_seconds + 1);
    app.on_tick_at(Duration::from_secs(1), end).unwrap();
    assert_eq!(app.screen, Screen::Result);
    let screen = rows(&app, 80, 24);
    let text = compact(&screen);
    for expected in ["詰まった遷移", "間隔の時系列"] {
        assert!(text.contains(expected), "missing {expected}:\n{}", screen.join("\n"));
    }
    assert!(!text.contains("拍からのずれ"), "{}", screen.join("\n"));
    // The stalled transitions give up rows before the second row of the
    // time series does.
    let series = screen
        .iter()
        .position(|row| compact(std::slice::from_ref(row)).contains("間隔の時系列"))
        .unwrap();
    assert!(
        screen[series + 1]
            .chars()
            .any(|character| rs_typing_trainer::practice::rhythm::BAR_LEVELS.contains(&character)),
        "{}",
        screen.join("\n")
    );
}
