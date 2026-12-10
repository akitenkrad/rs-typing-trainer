//! Playing screen — stats, keyboard, item timer, centred prompt, and footer.

use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Gauge, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::App;
use crate::game::word::WordState;
use crate::i18n::Msg;
use crate::layout::geometry::{Finger, geometry};
use crate::ui::bigtext::BigTextSize;
use crate::ui::keyboard::{
    FOCUS_FROM_COLOR, FOCUS_TO_COLOR, FocusTransitionKeys, KeyFeedback, KeyboardState, KeyboardStyle, KeyboardView, UnlockKeyboardState,
    resolve_style,
};
use crate::ui::theme::Theme;

/// How long the mistype flash effect lingers on screen.
const MISTYPE_FLASH_DURATION: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptLayoutStage {
    XlargeSelected,
    LargeSelected,
    LargeSimplified,
    LargeHidden,
    NormalKeyboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayingLayout {
    pub stage: PromptLayoutStage,
    pub bigtext: Option<BigTextSize>,
    pub keyboard_style: Option<KeyboardStyle>,
    pub prompt_rows: u16,
    pub prompt_gap_rows: u16,
    pub show_timer: bool,
    /// One muted row under the prompt naming where the sentence comes from
    /// (MYTASK-3637), taken from the spare rows or, for large running text,
    /// from one of the prompt's optional blank rows (`prompt_rows` is then one
    /// less than the prompt asked for).
    pub show_source: bool,
    /// With no row to spare, the card's helper row shows the source while it
    /// has no status message.
    pub source_in_helper_row: bool,
}

pub(crate) fn mistype_flash_active(app: &App) -> bool {
    let Some(game) = app.game.as_ref() else {
        return false;
    };
    let Some(at) = game.last_mistype_flash else {
        return false;
    };
    display_now(game).saturating_duration_since(at) < MISTYPE_FLASH_DURATION
}

pub fn render(frame: &mut Frame, app: &App) {
    render_with_footer(frame, app, None);
}

/// Render the ordinary playing screen, optionally replacing its final inner
/// row. Replay uses this to add controls without maintaining a second screen.
pub fn render_with_footer(frame: &mut Frame, app: &App, footer: Option<Line<'static>>) {
    let theme = Theme::from_name(&app.config.ui.theme);
    let lang = app.config.general.lang;
    let area = frame.area();

    let flashing = app.active_bench_id.is_none() && !app.config.session.blind && mistype_flash_active(app);
    let (border_style, title) = if app.active_bench_v3_part() == Some(crate::bench::BenchV3Part::W) {
        let label = match lang {
            crate::i18n::Lang::En => "Warm-up (not scored)",
            crate::i18n::Lang::Ja => "準備運動（採点しません）",
        };
        (Style::default().fg(theme.warning), format!(" {label} "))
    } else if flashing {
        (
            Style::default().fg(theme.mistype).add_modifier(Modifier::BOLD),
            format!(" {}  ✗ {} ", Msg::AppTitle.text(lang), Msg::MistypeTitle.text(lang)),
        )
    } else {
        (Style::default().fg(theme.fg), format!(" {} ", Msg::AppTitle.text(lang)))
    };

    let outer = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(border_style)
        .style(Style::default().fg(theme.fg));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let layout = resolve_playing_layout(app, inner);
    let show_focus = app.config.mode.kind == crate::config::ModeKind::Adaptive && !app.adaptive_focus.is_empty();
    let show_rhythm = rhythm_review_shown(app);
    // MYTASK-3633: a menu step with a live goal adds its meter row and puts
    // the goal's note in place of the combo/errors/accuracy row.
    let show_goal = crate::ui::live_goal::playing_goal(app).is_some();
    let unlock_rows = u16::from(app.config.mode.kind == crate::config::ModeKind::Unlock) * 2;
    let keyboard_rows = layout
        .keyboard_style
        .map_or(0, |style| style.height(app.config.keyboard.finger_guide) + unlock_rows);

    let mut constraints = vec![
        Constraint::Length(1), // top stats
    ];
    if show_focus {
        constraints.push(Constraint::Length(1));
    }
    // Order chosen by the user: keyboard on top, then the item timer, the
    // metrics, a gap when space permits, and the prompt in the lower area.
    // The prompt takes every remaining row, so its content stays top-aligned
    // rather than vertically centred.
    if layout.keyboard_style.is_some() {
        constraints.push(Constraint::Length(keyboard_rows));
    }
    if layout.show_timer {
        constraints.push(Constraint::Length(1));
    }
    if show_goal {
        constraints.push(Constraint::Length(1)); // live goal meter
    }
    constraints.push(Constraint::Length(1)); // combo, errors, accuracy (or the goal's note)
    // The rhythm review row sits right above the prompt, below the keyboard:
    // while typing the eyes stay on the word, and the top of the screen is
    // out of view (user request, 2026-12-10).
    if show_rhythm {
        constraints.push(Constraint::Length(RHYTHM_REVIEW_ROWS));
    }
    constraints.push(Constraint::Length(layout.prompt_gap_rows));
    constraints.push(Constraint::Min(layout.prompt_rows + u16::from(layout.show_source)));
    constraints.push(Constraint::Length(1)); // footer
    let chunks = Layout::default().direction(Direction::Vertical).constraints(constraints).split(inner);

    let mut index = 0;
    render_top_bar(frame, app, &theme, chunks[index]);
    index += 1;
    if show_focus {
        render_adaptive_focus(frame, app, &theme, chunks[index], layout.keyboard_style.is_some());
        index += 1;
    }
    if let Some(keyboard_style) = layout.keyboard_style {
        render_keyboard(frame, app, chunks[index], keyboard_style);
        index += 1;
    }
    if layout.show_timer {
        render_word_timer(frame, app, &theme, chunks[index]);
        index += 1;
    }
    if show_goal {
        crate::ui::live_goal::render_meter(frame, app, &theme, chunks[index]);
        index += 1;
        crate::ui::live_goal::render_note(frame, app, &theme, chunks[index]);
    } else if let Some(game) = app.game.as_ref() {
        render_sub_stats(frame, game, &theme, chunks[index], lang);
    }
    index += 1;
    if show_rhythm {
        render_rhythm_review(frame, app, &theme, chunks[index]);
        index += 1;
    }
    index += 1; // optional gap between metrics and prompt
    let prompt_area = chunks[index];
    if layout.show_source {
        // The source row comes out of the prompt area, so the prompt is drawn
        // one row shorter and the source goes right under what it used.
        let shorter = Rect::new(prompt_area.x, prompt_area.y, prompt_area.width, prompt_area.height.saturating_sub(1));
        let extent = crate::ui::prompt::render(frame, app, &theme, shorter, layout.bigtext);
        render_source(frame, app, &theme, prompt_area, extent.used.min(shorter.height));
    } else {
        let extent = crate::ui::prompt::render(frame, app, &theme, prompt_area, layout.bigtext);
        if layout.source_in_helper_row
            && let Some(row) = extent.free_helper_row
        {
            render_source(frame, app, &theme, prompt_area, row);
        }
    }
    index += 1;
    let footer_index = index;
    if let Some(footer) = footer {
        frame.render_widget(
            Paragraph::new(footer)
                .alignment(Alignment::Center)
                .style(Style::default().fg(theme.muted)),
            chunks[footer_index],
        );
    } else {
        render_footer(frame, app, &theme, chunks[footer_index]);
    }
}

/// The credit line of the prompt being typed, when it has a source. The
/// preview of the next prompts never shows one.
fn source_label(app: &App) -> Option<String> {
    let game = app.game.as_ref()?;
    if game.ime_warning {
        return None;
    }
    game.current_prompt.source.as_ref().map(|source| source.label(app.config.general.lang))
}

fn render_source(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, y: u16) {
    let Some(label) = source_label(app) else { return };
    if y >= area.height {
        return;
    }
    let width = area.width.saturating_sub(2);
    frame.render_widget(
        Paragraph::new(truncate_to_width(&label, usize::from(width)))
            .alignment(Alignment::Center)
            .style(Style::default().fg(theme.muted)),
        Rect::new(area.x.saturating_add(1), area.y + y, width, 1),
    );
}

pub fn resolve_playing_layout(app: &App, inner: Rect) -> PlayingLayout {
    let show_focus = app.config.mode.kind == crate::config::ModeKind::Adaptive && !app.adaptive_focus.is_empty();
    let show_rhythm = rhythm_review_shown(app);
    let show_goal = crate::ui::live_goal::playing_goal(app).is_some();
    let base_rows = 3 + u16::from(show_focus) + u16::from(show_rhythm) * RHYTHM_REVIEW_ROWS + u16::from(show_goal);
    let keyboard_requested = (app.active_bench_id.is_some() && app.active_bench_v3_part().is_none()) || app.config.keyboard.show != "hidden";
    let requested_style = KeyboardStyle::parse(&app.config.keyboard.style);
    let unlock_rows = u16::from(app.config.mode.kind == crate::config::ModeKind::Unlock) * 2;
    let keyboard_height = |style: Option<KeyboardStyle>| style.map_or(0, |style| style.height(app.config.keyboard.finger_guide) + unlock_rows);
    let fits = |size: Option<BigTextSize>, style: Option<KeyboardStyle>| {
        let prompt_rows = prompt_rows(app, size, inner.width);
        let width_ok = style.is_none_or(|style| style.width() <= inner.width);
        width_ok && base_rows.saturating_add(prompt_rows).saturating_add(keyboard_height(style)) <= inner.height
    };
    let selected = keyboard_requested.then_some(requested_style);
    let mut candidates = Vec::new();
    if app.config.display.prompt_style != "normal" {
        candidates.push((PromptLayoutStage::XlargeSelected, Some(BigTextSize::Dot16), selected));
        candidates.push((PromptLayoutStage::LargeSelected, Some(BigTextSize::Dot12), selected));
        if keyboard_requested {
            let simpler: &[KeyboardStyle] = match requested_style {
                KeyboardStyle::Keycap => &[KeyboardStyle::Raised, KeyboardStyle::Plain],
                KeyboardStyle::Raised => &[KeyboardStyle::Plain],
                KeyboardStyle::Plain => &[],
            };
            candidates.extend(
                simpler
                    .iter()
                    .copied()
                    .map(|style| (PromptLayoutStage::LargeSimplified, Some(BigTextSize::Dot12), Some(style))),
            );
        }
        candidates.push((PromptLayoutStage::LargeHidden, Some(BigTextSize::Dot12), None));
    }
    for (stage, bigtext, keyboard_style) in candidates {
        if fits(bigtext, keyboard_style) {
            let prompt_rows = prompt_rows(app, bigtext, inner.width);
            let used = base_rows + prompt_rows + keyboard_height(keyboard_style);
            let optional = resolve_optional_rows(app, inner.height, used, bigtext);
            return PlayingLayout {
                stage,
                bigtext,
                keyboard_style,
                prompt_rows: prompt_rows - u16::from(optional.source_borrows_prompt_row),
                prompt_gap_rows: optional.prompt_gap_rows,
                show_timer: optional.show_timer,
                show_source: optional.show_source,
                source_in_helper_row: optional.source_in_helper_row,
            };
        }
    }

    let normal_rows = prompt_rows(app, None, inner.width);
    let keyboard_room = inner.height.saturating_sub(base_rows + normal_rows + unlock_rows);
    let keyboard_style = keyboard_requested
        .then(|| {
            resolve_style(
                &app.config.keyboard.style,
                Rect::new(inner.x, inner.y, inner.width, keyboard_room),
                app.config.keyboard.finger_guide,
            )
        })
        .flatten();
    let used = base_rows + normal_rows + keyboard_height(keyboard_style);
    let optional = resolve_optional_rows(app, inner.height, used, None);
    // A card cut short has no helper row to share.
    let clamped = normal_rows > inner.height.saturating_sub(base_rows);
    PlayingLayout {
        stage: PromptLayoutStage::NormalKeyboard,
        bigtext: None,
        keyboard_style,
        prompt_rows: normal_rows.min(inner.height.saturating_sub(base_rows)),
        prompt_gap_rows: optional.prompt_gap_rows,
        show_timer: optional.show_timer,
        show_source: optional.show_source,
        source_in_helper_row: optional.source_in_helper_row && !clamped,
    }
}

struct OptionalRows {
    show_timer: bool,
    show_source: bool,
    source_borrows_prompt_row: bool,
    source_in_helper_row: bool,
    prompt_gap_rows: u16,
}

/// Spends the rows left after the prompt, keyboard and fixed rows: the item
/// timer first, then the source line, then the gap above the prompt. With no
/// row left for the source, the prompt may lend one (`SourceRoom`); the
/// prompt's text, the fixed rows and the footer are never given up for it.
fn resolve_optional_rows(app: &App, available: u16, required: u16, bigtext: Option<BigTextSize>) -> OptionalRows {
    use crate::ui::prompt::SourceRoom;
    let spare = available.saturating_sub(required);
    let show_timer = timer_requested(app) && spare > 0;
    let spare_after_timer = spare.saturating_sub(u16::from(show_timer));
    let wanted = source_label(app).is_some();
    let room = if wanted && spare_after_timer == 0 {
        crate::ui::prompt::source_room(app, bigtext)
    } else {
        SourceRoom::None
    };
    let source_borrows_prompt_row = room == SourceRoom::BlankRow;
    let show_source = wanted && (spare_after_timer > 0 || source_borrows_prompt_row);
    let spare_after_source = spare_after_timer.saturating_sub(u16::from(show_source && !source_borrows_prompt_row));
    let prompt_gap_rows = match spare_after_source {
        0 => 0,
        1..=3 => 1,
        _ => 2,
    };
    OptionalRows {
        show_timer,
        show_source,
        source_borrows_prompt_row,
        source_in_helper_row: room == SourceRoom::HelperRow,
        prompt_gap_rows,
    }
}

fn timer_requested(app: &App) -> bool {
    !matches!(
        app.config.mode.kind,
        crate::config::ModeKind::Sentence | crate::config::ModeKind::Phrase | crate::config::ModeKind::Endurance
    ) && !app.config.mode.prompt_unit().is_running_text()
        && !app.config.session.item_timeout().is_zero()
}

fn prompt_rows(app: &App, size: Option<BigTextSize>, width: u16) -> u16 {
    crate::ui::prompt::rows(app, size, width)
}

fn display_now(game: &crate::app::GameState) -> Instant {
    game.started_at.checked_add(game.elapsed).unwrap_or(game.started_at)
}

/// Rows of the review row of the last word (design 02 §3.6.2 1): the
/// letters and the bars under the gaps between them.
pub const RHYTHM_REVIEW_ROWS: u16 = 2;

/// Whether the playing screen shows the review row of the last word: the
/// rhythm practice of a word prompt (a `rhythm` session or the rhythm row's
/// goal) with `rhythm.review` not `off`. Running text gets the stall marks
/// above the prompt instead.
pub fn rhythm_review_shown(app: &App) -> bool {
    app.rhythm_live.is_some()
        && app.active_bench_id.is_none()
        && app.config.rhythm.review != crate::config::RhythmReview::Off
        && app.game.is_some()
        && !crate::ui::prompt::is_running_text(app)
}

/// The colour of a stall level (the bars, the marks and the time series).
pub(crate) fn stall_color(level: crate::practice::rhythm::StallLevel, theme: &Theme) -> Color {
    match level {
        crate::practice::rhythm::StallLevel::Even => theme.fg,
        crate::practice::rhythm::StallLevel::Slow => theme.warning,
        crate::practice::rhythm::StallLevel::Stall => theme.mistype,
    }
}

/// The longest interval of a word as the review row notes it:
/// `r→e 410 ms（×2.3）`.
pub(crate) fn stall_note(from: char, to: char, ms: f64, baseline: Option<f64>, lang: crate::i18n::Lang) -> String {
    match (baseline.filter(|baseline| *baseline > 0.0), lang) {
        (Some(baseline), crate::i18n::Lang::Ja) => format!("{from}→{to} {ms:.0} ms（×{:.1}）", ms / baseline),
        (Some(baseline), crate::i18n::Lang::En) => format!("{from}→{to} {ms:.0} ms (×{:.1})", ms / baseline),
        (None, _) => format!("{from}→{to} {ms:.0} ms"),
    }
}

/// The two rows of the review row: the letters of the word typed last (the
/// romaji of a Japanese word, after its kana) with the longest interval
/// noted on the right, and under each gap between letters a bar of its
/// interval against the baseline (design 02 §3.6.2 1).
pub fn rhythm_review_lines(app: &App, theme: &Theme, width: usize) -> [Line<'static>; 2] {
    use crate::i18n::Lang;
    use crate::practice::rhythm::{SESSION_BASELINE_MIN_INTERVALS, StallLevel, classify, review_layout};

    let lang = app.config.general.lang;
    let muted = Style::default().fg(theme.muted);
    let (Some(rhythm), Some(game)) = (app.rhythm_live.as_ref(), app.game.as_ref()) else {
        return [Line::default(), Line::default()];
    };
    let snapshot = &rhythm.snapshot;
    let baseline = snapshot.baseline_ms();
    let Some(word) = snapshot.review_word() else {
        let text = match lang {
            Lang::En => "The intervals of each word appear here after you type it",
            Lang::Ja => "語を打ち終えると，ここに文字の間隔が出ます",
        };
        return [Line::from(Span::styled(truncate_to_width(text, width), muted)), Line::default()];
    };
    if app.config.rhythm.review == crate::config::RhythmReview::Stalls
        && baseline.is_none_or(|baseline| word.worst_level(baseline) < StallLevel::Slow)
    {
        return [Line::default(), Line::default()];
    }
    let label = game
        .session
        .log()
        .items
        .iter()
        .find(|item| item.idx == word.item_idx)
        .and_then(|item| item.reading.clone())
        .unwrap_or_default();
    let longest = word.longest_gap().and_then(|gap| word.gaps[gap].map(|ms| (gap, ms)));
    let (note, note_level) = match longest {
        Some((gap, ms)) => (
            stall_note(word.chars[gap], word.chars[gap + 1], ms, baseline, lang),
            baseline.map_or(StallLevel::Even, |baseline| classify(ms, baseline)),
        ),
        None => (String::new(), StallLevel::Even),
    };
    let note = if baseline.is_none() {
        let have = snapshot.intervals.len().min(SESSION_BASELINE_MIN_INTERVALS);
        match lang {
            Lang::En => format!("measuring your baseline {have}/{SESSION_BASELINE_MIN_INTERVALS}"),
            Lang::Ja => format!("基準を測定中 {have}/{SESSION_BASELINE_MIN_INTERVALS}"),
        }
    } else {
        note
    };
    let label_width = label.width();
    let note_width = note.width();
    let layout = review_layout(word, baseline, label_width, note_width, width);
    let total = layout.width(label_width, note_width);
    let offset = width.saturating_sub(total) / 2;
    let letters_start = offset + if layout.show_label { label_width + 2 } else { 0 };
    let mut top = vec![Span::raw(" ".repeat(offset))];
    if layout.show_label {
        top.push(Span::styled(format!("{label}  "), muted));
    }
    top.push(Span::styled(
        layout.letters.clone(),
        Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
    ));
    if layout.show_note {
        let style = if note_level >= StallLevel::Slow && baseline.is_some() {
            Style::default().fg(stall_color(note_level, theme)).add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        top.push(Span::raw("  "));
        top.push(Span::styled(note, style));
    }
    let mut bottom = vec![Span::raw(" ".repeat(letters_start))];
    let mut column = 0;
    for (bar_column, bar, level) in &layout.bars {
        bottom.push(Span::raw(" ".repeat(bar_column.saturating_sub(column))));
        bottom.push(Span::styled(bar.to_string(), Style::default().fg(stall_color(*level, theme))));
        column = bar_column + 1;
    }
    [Line::from(top), Line::from(bottom)]
}

fn render_rhythm_review(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let lines = rhythm_review_lines(app, theme, usize::from(area.width.saturating_sub(2)));
    let inner = Rect::new(area.x.saturating_add(1), area.y, area.width.saturating_sub(2), area.height);
    frame.render_widget(Paragraph::new(lines.to_vec()), inner);
}

/// Whether the cursor shows a live stall (`rhythm.live_stall`, design 02
/// §3.6.2 5): inside a word of the rhythm practice, the time since the last
/// keystroke has reached 1.5 times the baseline.
pub(crate) fn live_stall_active(app: &App) -> bool {
    if !app.config.rhythm.live_stall || app.active_bench_id.is_some() {
        return false;
    }
    let (Some(rhythm), Some(game)) = (app.rhythm_live.as_ref(), app.game.as_ref()) else {
        return false;
    };
    let log = game.session.log();
    let (Some(item), Some(last)) = (log.items.last(), log.keystrokes.last()) else {
        return false;
    };
    let target = game.current_prompt.target.chars().collect::<Vec<_>>();
    let index = game.typed_index;
    let inside_word = last.item_idx == item.idx
        && index > 0
        && target.get(index).is_some_and(|character| !character.is_whitespace())
        && target.get(index - 1).is_some_and(|character| !character.is_whitespace());
    let since_ms = game.elapsed.as_secs_f64() * 1_000.0 - last.t_us as f64 / 1_000.0;
    crate::practice::rhythm::live_stall(rhythm.snapshot.baseline_ms(), since_ms, inside_word)
}

fn render_adaptive_focus(frame: &mut Frame, app: &App, theme: &Theme, area: Rect, keyboard_visible: bool) {
    let active = current_focus_transition(app);
    let mut spans = Vec::new();
    if keyboard_visible {
        let label = match app.config.general.lang {
            crate::i18n::Lang::En => "Focus",
            crate::i18n::Lang::Ja => "重点",
        };
        spans.push(Span::styled(
            format!("{label}  "),
            Style::default().fg(theme.warning).add_modifier(Modifier::BOLD),
        ));
        for (index, row) in app.adaptive_focus.iter().take(5).enumerate() {
            if index > 0 {
                spans.push(Span::raw("  "));
            }
            let pair = row.from.chars().next().zip(row.to.chars().next());
            if pair.is_some_and(|(from, to)| active.is_some_and(|value| value.0 == from && value.1 == to)) {
                spans.extend(focus_pair_spans(&row.from, &row.to));
            } else {
                spans.push(Span::styled(format!("[{}]→[{}]", row.from, row.to), Style::default().fg(theme.muted)));
            }
        }
    } else {
        let label = match app.config.general.lang {
            crate::i18n::Lang::En => "Today's focus",
            crate::i18n::Lang::Ja => "今日の重点",
        };
        spans.push(Span::styled(
            format!("{label}: "),
            Style::default().fg(theme.warning).add_modifier(Modifier::BOLD),
        ));
        let reason_lang = match app.config.general.lang {
            crate::i18n::Lang::En => "en",
            crate::i18n::Lang::Ja => "ja",
        };
        for (index, row) in app.adaptive_focus.iter().take(5).enumerate() {
            if index > 0 {
                spans.push(Span::raw("  "));
            }
            let pair = row.from.chars().next().zip(row.to.chars().next());
            if pair.is_some_and(|(from, to)| active.is_some_and(|value| value.0 == from && value.1 == to)) {
                spans.extend(focus_reason_pair_spans(&row.from, &row.to));
                spans.push(Span::styled(
                    format!(" ({})", row.reason(reason_lang)),
                    Style::default().fg(theme.warning).add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(
                    format!("{}→{} ({})", row.from, row.to, row.reason(reason_lang)),
                    Style::default().fg(theme.warning).add_modifier(Modifier::BOLD),
                ));
            }
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).alignment(Alignment::Center), area);
}

fn focus_pair_spans<'a>(from: &'a str, to: &'a str) -> Vec<Span<'a>> {
    vec![
        Span::raw("["),
        Span::styled(from, Style::default().fg(Color::Black).bg(FOCUS_FROM_COLOR).add_modifier(Modifier::BOLD)),
        Span::raw("]→["),
        Span::styled(to, Style::default().fg(Color::Black).bg(FOCUS_TO_COLOR).add_modifier(Modifier::BOLD)),
        Span::raw("]"),
    ]
}

fn focus_reason_pair_spans<'a>(from: &'a str, to: &'a str) -> Vec<Span<'a>> {
    vec![
        Span::styled(from, Style::default().fg(Color::Black).bg(FOCUS_FROM_COLOR).add_modifier(Modifier::BOLD)),
        Span::raw("→"),
        Span::styled(to, Style::default().fg(Color::Black).bg(FOCUS_TO_COLOR).add_modifier(Modifier::BOLD)),
    ]
}

fn current_focus_transition(app: &App) -> Option<(char, char, crate::practice::adaptive::FocusTransitionPhase)> {
    let game = app.game.as_ref()?;
    let focus = app
        .adaptive_focus
        .iter()
        .filter_map(|row| row.from.chars().next().zip(row.to.chars().next()))
        .collect::<Vec<_>>();
    crate::practice::adaptive::focus_transition_at(&focus, &game.session.current_guide(), game.session.position())
}

fn render_keyboard(frame: &mut Frame, app: &App, area: Rect, keyboard_style: KeyboardStyle) {
    let Some(game) = app.game.as_ref() else { return };
    let Some(mut geometry) = geometry(&app.config.keyboard.geometry) else {
        return;
    };
    if app.config.keyboard.digit6_finger == "right-index" {
        geometry = geometry.with_digit6_finger(Finger::RightIndex);
    }
    let layout = app.practice_layout();
    let focus = current_focus_transition(app).and_then(|(from, to, phase)| {
        Some(FocusTransitionKeys {
            from_code: layout.stroke_for(from)?.code,
            to_code: layout.stroke_for(to)?.code,
            phase,
        })
    });
    let next = game
        .session
        .expected()
        .and_then(|expected| expected.chars().next())
        .and_then(|expected| layout.stroke_for(expected));
    let last = game
        .last_key_flash
        .filter(|at| display_now(game).saturating_duration_since(*at) < Duration::from_millis(150))
        .and_then(|_| {
            game.last_pressed_code.as_ref().map(|pressed| KeyFeedback {
                pressed_code: pressed.clone(),
                expected_code: game.last_expected_code.clone(),
                correct: game.last_key_correct,
            })
        });
    let state = KeyboardState {
        next,
        last,
        focus,
        heatmap: Default::default(),
        fade: app.keyboard_fade.clone(),
        unlock: app.unlock_state.as_ref().map(|unlock| {
            let unlocked_codes = unlock
                .unlocked
                .chars()
                .filter_map(|character| layout.stroke_for(character).map(|stroke| stroke.code))
                .collect();
            let next_code = crate::practice::unlock::unlock_sequence(layout, &geometry, app.config.unlock.order)
                .into_iter()
                .find(|character| !unlock.unlocked.contains(*character))
                .and_then(|character| layout.stroke_for(character).map(|stroke| stroke.code));
            UnlockKeyboardState { unlocked_codes, next_code }
        }),
    };
    let keyboard_area = if app.config.mode.kind == crate::config::ModeKind::Unlock && area.height >= 3 {
        Rect::new(area.x, area.y, area.width, area.height - 2)
    } else {
        area
    };
    crate::ui::keyboard::render_with_images(
        frame,
        keyboard_area,
        &geometry,
        layout,
        &state,
        KeyboardView {
            show: if app.active_bench_id.is_some() {
                "full"
            } else {
                &app.config.keyboard.show
            },
            style: keyboard_style.as_str(),
            finger_guide: app.config.keyboard.finger_guide,
        },
        crate::ui::keyboard::KeyboardImageContext {
            detection: &app.graphics,
            cache: &app.keyboard_images,
        },
    );
    if app.config.mode.kind == crate::config::ModeKind::Unlock && area.height >= 3 {
        let streak = app.unlock_state.as_ref().map_or(0, |state| state.streak);
        let labels = match app.config.general.lang {
            crate::i18n::Lang::En => (" Unlocked  ", " Next  ", " Locked"),
            crate::i18n::Lang::Ja => (" 解放済み  ", " 次に解放  ", " 未解放"),
        };
        let legend = Line::from(vec![
            Span::styled("■", Style::default().fg(Color::Black).bg(Color::DarkGray)),
            Span::raw(labels.0),
            Span::styled("■", Style::default().fg(Color::Black).bg(Color::Yellow)),
            Span::raw(labels.1),
            Span::styled("□", Style::default().fg(Color::DarkGray)),
            Span::raw(labels.2),
        ]);
        let progress = match app.config.general.lang {
            crate::i18n::Lang::En => format!("Next unlock: {streak} / 3 (accuracy 97%+ · {:.0} WPM+)", app.config.unlock.target_wpm),
            crate::i18n::Lang::Ja => format!(
                "次の解放まで: {streak} / 3 回（正確さ 97% 以上・{:.0} WPM 以上）",
                app.config.unlock.target_wpm
            ),
        };
        frame.render_widget(
            Paragraph::new(legend).alignment(Alignment::Center),
            Rect::new(area.x, area.bottom() - 2, area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(progress).alignment(Alignment::Center),
            Rect::new(area.x, area.bottom() - 1, area.width, 1),
        );
    }
}

fn render_top_bar(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let Some(game) = app.game.as_ref() else { return };
    let elapsed = game.elapsed;
    let total = if app.config.mode.kind == crate::config::ModeKind::Endurance {
        Duration::from_secs(app.config.endurance.minutes * 60)
    } else {
        app.config.session.duration()
    };
    let remaining = total.saturating_sub(elapsed);
    let secs = elapsed.as_secs_f64().max(0.001);
    let wpm = (game.metrics.correct_chars as f64 / 5.0) / (secs / 60.0);

    let mut spans = vec![
        Span::styled(
            format!(" {}: ", Msg::Time.text(app.config.general.lang)),
            Style::default().fg(theme.muted),
        ),
        Span::styled(
            format!(
                "{:02}:{:02} / {:02}:{:02}",
                elapsed.as_secs() / 60,
                elapsed.as_secs() % 60,
                total.as_secs() / 60,
                total.as_secs() % 60,
            ),
            Style::default().fg(if remaining.as_secs() < 10 { theme.warning } else { theme.fg }),
        ),
        Span::raw("     "),
        Span::styled(format!("{}: ", Msg::Wpm.text(app.config.general.lang)), Style::default().fg(theme.muted)),
        Span::styled(format!("{:5.1}", wpm), Style::default().fg(theme.accent)),
        Span::raw("     "),
        Span::styled(
            format!("{}: ", Msg::Words.text(app.config.general.lang)),
            Style::default().fg(theme.muted),
        ),
        Span::styled(format!("{}", game.metrics.completed_words), Style::default().fg(theme.fg)),
    ];
    if let Some(target) = app.config.pacer.target_wpm.filter(|_| app.active_bench_id.is_none()) {
        spans.push(Span::raw("     "));
        spans.push(Span::styled(
            match app.config.general.lang {
                crate::i18n::Lang::En => format!("Pace: {target:.0} WPM"),
                crate::i18n::Lang::Ja => format!("ペース: {target:.0} WPM"),
            },
            Style::default().fg(theme.warning),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// What the marker row above the prompt shows: the pacer, the ghost and the
/// stall marks of the rhythm practice in running text (design 02 §3.6.2 2).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PromptMarkers {
    pub pacer: Option<usize>,
    pub ghost: Option<usize>,
    /// The position of each character typed after a stall, with its level.
    pub stalls: Vec<(usize, crate::practice::rhythm::StallLevel)>,
}

/// The marker row of the prompt, or `None` when it has nothing to show. The
/// row is kept for the whole rhythm practice in running text, so the prompt
/// does not move when the first stall is marked.
pub(crate) fn prompt_markers(app: &App) -> Option<PromptMarkers> {
    let (pacer, ghost) = progress_positions(app).unwrap_or((None, None));
    let stall_row = app.active_bench_id.is_none()
        && app.config.rhythm.review != crate::config::RhythmReview::Off
        && app.rhythm_live.is_some()
        && crate::ui::prompt::is_running_text(app);
    let stalls = match (stall_row, app.rhythm_live.as_ref(), app.game.as_ref()) {
        (true, Some(rhythm), Some(game)) => game
            .session
            .log()
            .items
            .last()
            .map(|item| rhythm.snapshot.stall_marks(item.idx))
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    (pacer.is_some() || ghost.is_some() || stall_row).then_some(PromptMarkers { pacer, ghost, stalls })
}

pub(crate) fn progress_positions(app: &App) -> Option<(Option<usize>, Option<usize>)> {
    let game = app.game.as_ref()?;
    let item = game.session.log().items.last()?;
    let session_elapsed = game.elapsed;
    let item_elapsed = game.elapsed.saturating_sub(Duration::from_micros(item.shown_us));
    let length = game.current_prompt.target.chars().count();
    let pacer = app
        .config
        .pacer
        .target_wpm
        .map(|target| crate::practice::pacer::cursor_position(target, item_elapsed, length));
    let ghost = game.ghost.as_ref().and_then(|track| {
        if app.active_bench_id.is_some() {
            Some(track.position_for_item(session_elapsed, item.idx))
        } else if track.applies_to_sentence(&game.current_prompt.text) {
            Some(track.position_for_item(item_elapsed, 0))
        } else {
            None
        }
    });
    (pacer.is_some() || ghost.is_some()).then_some((pacer, ghost))
}

fn render_word_timer(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let Some(game) = app.game.as_ref() else { return };
    let limit = app.config.session.item_timeout();
    let elapsed = if matches!(game.current_word.state, WordState::Active) {
        display_now(game).saturating_duration_since(game.word_started_at)
    } else {
        std::time::Duration::ZERO
    };
    let ratio = if limit.is_zero() {
        1.0
    } else {
        (1.0 - elapsed.as_secs_f64() / limit.as_secs_f64()).clamp(0.0, 1.0)
    };
    let bar_color = if ratio < 0.2 { theme.mistype } else { theme.accent };
    let label = format!(
        "{}  {:.1} / {:.1} s",
        Msg::WordTimer.text(app.config.general.lang),
        elapsed.as_secs_f32(),
        limit.as_secs_f32()
    );
    let gauge = Gauge::default()
        .block(Block::default())
        .gauge_style(Style::default().fg(bar_color))
        .ratio(ratio)
        .label(label);
    frame.render_widget(gauge, area);
}

fn render_sub_stats(frame: &mut Frame, game: &crate::app::GameState, theme: &Theme, area: Rect, lang: crate::i18n::Lang) {
    let acc = if game.metrics.total_chars_typed == 0 {
        100.0
    } else {
        100.0 * game.metrics.correct_chars as f64 / game.metrics.total_chars_typed as f64
    };
    let line = Line::from(vec![
        Span::styled(format!("{}: ", Msg::Combo.text(lang)), Style::default().fg(theme.muted)),
        Span::styled(format!("{:>3}", game.combo), Style::default().fg(theme.accent)),
        Span::raw("    "),
        Span::styled(format!("{}: ", Msg::Mistypes.text(lang)), Style::default().fg(theme.muted)),
        Span::styled(format!("{:>3}", game.metrics.mistypes_total), Style::default().fg(theme.mistype)),
        Span::raw("    "),
        Span::styled(format!("{}: ", Msg::Accuracy.text(lang)), Style::default().fg(theme.muted)),
        Span::styled(format!("{:>5.1}%", acc), Style::default().fg(theme.correct)),
    ]);
    frame.render_widget(Paragraph::new(line).alignment(Alignment::Center), area);
}

fn render_footer(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let Some(game) = app.game.as_ref() else { return };
    let abort = if app.abort_confirmation_active() && app.menu_active_step.is_some() {
        Msg::MenuAbortConfirmHint.text(app.config.general.lang)
    } else if app.abort_confirmation_active() {
        Msg::AbortConfirmHint.text(app.config.general.lang)
    } else {
        Msg::AbortHint.text(app.config.general.lang)
    };
    let blind_notice = if app.active_bench_id.is_none() && app.config.session.blind {
        match app.config.general.lang {
            crate::i18n::Lang::En => "Blind: advance forced    ",
            crate::i18n::Lang::Ja => "ブラインド: advance を強制    ",
        }
    } else {
        ""
    };
    let reading_report = if app.reading_report_kind().is_some() {
        match app.config.general.lang {
            crate::i18n::Lang::En => "[Ctrl+R/F2] Reading is wrong    ",
            crate::i18n::Lang::Ja => "[Ctrl+R/F2] 読みが違う    ",
        }
    } else {
        ""
    };
    let abort_width = UnicodeWidthStr::width(abort) + UnicodeWidthStr::width(reading_report) + UnicodeWidthStr::width(blind_notice);
    let area_width = usize::from(area.width);
    let separator_width = usize::from(app.config.session.preview_items > 0) * 2;
    let preview_width = area_width.saturating_sub(abort_width + separator_width);
    let preview = if app.config.session.preview_items > 0 {
        let previews = game
            .preview_prompts
            .iter()
            .take(app.config.session.preview_items)
            .map(|prompt| prompt.text.as_str())
            .collect::<Vec<_>>()
            .join("  ·  ");
        truncate_to_width(&format!("{}: {previews}", Msg::Next.text(app.config.general.lang)), preview_width)
    } else {
        String::new()
    };
    let padding = area_width.saturating_sub(UnicodeWidthStr::width(preview.as_str()) + abort_width);
    let spans = vec![
        Span::styled(preview, Style::default().fg(theme.muted)),
        Span::raw(" ".repeat(padding)),
        Span::styled(blind_notice, Style::default().fg(theme.warning)),
        Span::styled(reading_report, Style::default().fg(theme.warning)),
        Span::styled(abort, Style::default().fg(theme.warning)),
    ];
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn truncate_to_width(text: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_owned();
    }
    if max_width == 0 {
        return String::new();
    }
    let content_width = max_width.saturating_sub(1);
    let mut result = String::new();
    let mut width = 0;
    for character in text.chars() {
        let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
        if width + character_width > content_width {
            break;
        }
        result.push(character);
        width += character_width;
    }
    result.push('…');
    result
}
