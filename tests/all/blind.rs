use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use rs_typing_trainer::config::{Config, ErrorMode};
use rs_typing_trainer::ui;

use crate::common;
use common::test_app;

fn key(character: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE)
}

#[test]
fn blind_hides_typed_feedback_shows_item_result_and_forces_advance() {
    let mut config = Config::default();
    config.mode.keys = "ab".into();
    config.mode.random.word_length = 2;
    config.game.word_length = 2;
    config.session.blind = true;
    config.session.error_mode = ErrorMode::Stop;
    config.ui.animation_enabled = false;
    let mut app = test_app(config);
    let now = Instant::now();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_key_at(enter, now);
    app.handle_key_at(enter, now);
    common::accept_briefing(&mut app, now);
    app.on_tick_at(Duration::from_secs(3), now).unwrap();
    app.on_tick_at(Duration::ZERO, now).unwrap();
    assert_eq!(app.game.as_ref().unwrap().session.log().error_mode, ErrorMode::Advance);

    let first = app.game.as_ref().unwrap().session.expected().unwrap().chars().next().unwrap();
    app.handle_key_at(key(first), now + Duration::from_millis(10));
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| ui::render(frame, &app)).unwrap();
    let typed = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .find(|cell| cell.symbol() == first.to_string())
        .unwrap();
    assert_ne!(typed.style().fg, Some(Color::Green));
    let during = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(!during.contains("Got '"), "{during}");
    assert!(during.contains("Blind: advance forced"), "{during}");

    let second = app.game.as_ref().unwrap().session.expected().unwrap().chars().next().unwrap();
    app.handle_key_at(key(second), now + Duration::from_millis(20));
    terminal.draw(|frame| ui::render(frame, &app)).unwrap();
    let completed = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect::<String>();
    assert!(completed.contains("Correct"), "{completed}");
}

fn start_blind_game(word_length: usize) -> (common::TestApp, Instant) {
    let mut config = Config::default();
    config.mode.keys = "ab".into();
    config.mode.random.word_length = word_length;
    config.game.word_length = word_length;
    config.session.blind = true;
    config.session.error_mode = ErrorMode::Stop;
    config.ui.animation_enabled = false;
    let mut app = test_app(config);
    let now = Instant::now();
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    app.handle_key_at(enter, now);
    app.handle_key_at(enter, now);
    common::accept_briefing(&mut app, now);
    app.on_tick_at(Duration::from_secs(3), now).unwrap();
    app.on_tick_at(Duration::ZERO, now).unwrap();
    (app, now)
}

fn expected_char(app: &common::TestApp) -> char {
    app.game.as_ref().unwrap().session.expected().unwrap().chars().next().unwrap()
}

#[test]
fn blind_caret_follows_the_judge_after_a_mistype_and_backspace() {
    let (mut app, now) = start_blind_game(6);
    let mut at = now;
    let mut press = |app: &mut common::TestApp, code: KeyCode| {
        at += Duration::from_millis(10);
        app.handle_key_at(KeyEvent::new(code, KeyModifiers::NONE), at);
        let game = app.game.as_ref().unwrap();
        (game.session.position(), game.typed_index)
    };

    let first = expected_char(&app);
    assert_eq!(press(&mut app, KeyCode::Char(first)), (1, 1));
    // A mistype advances the judge; the caret must move with it.
    assert_eq!(press(&mut app, KeyCode::Char('z')), (2, 2));
    // The next correct key is judged at the caret shown on screen.
    let third = expected_char(&app);
    assert_eq!(press(&mut app, KeyCode::Char(third)), (3, 3));
    assert!(app.game.as_ref().unwrap().session.log().keystrokes.last().unwrap().correct);
    // Backspace moves the judge back in advance mode; the caret follows.
    assert_eq!(press(&mut app, KeyCode::Backspace), (2, 2));
}
