//! The rhythm practice on the result screen and in the live goal's band
//! (design 02 §3.6.2 3 and 4). The numbers come from `practice::rhythm`;
//! this module lays them out.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::i18n::{Lang, Msg};
use crate::practice::rhythm::{
    BaselineSource, RhythmSnapshot, TOP_STALLS, TimelineEntry, bar_char, bar_height, classify, fit_timeline, recent_timeline, stalled_transitions,
    timeline,
};
use crate::ui::playing::stall_color;
use crate::ui::theme::Theme;

/// The rhythm practice of the session whose result is on screen, once it
/// was just played: a `rhythm` session or one with the rhythm row's goal.
pub fn result_snapshot(app: &App) -> Option<&RhythmSnapshot> {
    if app.result_origin != crate::app::ResultOrigin::JustPlayed || app.active_bench_id.is_some() {
        return None;
    }
    app.rhythm_live.as_ref().map(|rhythm| &rhythm.snapshot)
}

/// The lines the result screen adds for the rhythm practice in `width`
/// columns: the baseline, the stalled transitions (most frequent first, at
/// most five, with their count and mean) and the time series of the
/// within-word intervals in two rows of blocks with the word boundaries as
/// gaps and the stalls coloured. Within `max_rows` the stalled transitions
/// give up rows first (the least frequent go), so the time series stays.
pub fn result_lines(snapshot: &RhythmSnapshot, lang: Lang, width: usize, max_rows: usize, theme: &Theme) -> Vec<Line<'static>> {
    let muted = Style::default().fg(theme.muted);
    let Some(baseline) = snapshot.baseline else {
        return vec![Line::from(Span::styled(Msg::RhythmNoBaseline.text(lang).to_owned(), muted))];
    };
    let mut lines = Vec::new();
    let source = match baseline.source {
        BaselineSource::History => Msg::RhythmBaselineHistory,
        BaselineSource::Session => Msg::RhythmBaselineSession,
    };
    lines.push(Line::from(Span::styled(
        match lang {
            Lang::En => format!("Baseline interval {:.0} ms ({})", baseline.ms, source.text(lang)),
            Lang::Ja => format!("基準間隔 {:.0} ms（{}）", baseline.ms, source.text(lang)),
        },
        muted,
    )));
    let timeline = timeline_lines(snapshot, baseline.ms, lang, width, theme);
    let stall_rows = max_rows.saturating_sub(1 + timeline.len()).max(1);
    lines.extend(stall_lines(snapshot, baseline.ms, lang, width, stall_rows, theme));
    lines.extend(timeline);
    lines.truncate(max_rows);
    lines
}

/// The stalled transitions, wrapped to `width` after their label, in at most
/// `max_lines` lines.
fn stall_lines(snapshot: &RhythmSnapshot, baseline: f64, lang: Lang, width: usize, max_lines: usize, theme: &Theme) -> Vec<Line<'static>> {
    let prefix = format!("{} ", Msg::RhythmStalledTransitions.text(lang));
    let indent = prefix.width();
    let rows = stalled_transitions(&snapshot.words, baseline);
    let label_style = Style::default().fg(theme.muted);
    if rows.is_empty() {
        return vec![Line::from(vec![
            Span::styled(prefix, label_style),
            Span::styled(Msg::RhythmNoStalls.text(lang).to_owned(), Style::default().fg(theme.correct)),
        ])];
    }
    let mut lines = Vec::new();
    let mut spans = vec![Span::styled(prefix, label_style)];
    let mut used = indent;
    for row in rows.iter().take(TOP_STALLS) {
        let text = match lang {
            Lang::En => format!("{} ×{} {:.0} ms", row.label(), row.count, row.mean_ms),
            Lang::Ja => format!("{} {}回 {:.0} ms", row.label(), row.count, row.mean_ms),
        };
        let gap = if used > indent { 3 } else { 0 };
        if used > indent && used + gap + text.width() > width {
            if lines.len() + 1 >= max_lines {
                break;
            }
            lines.push(Line::from(std::mem::take(&mut spans)));
            spans.push(Span::raw(" ".repeat(indent)));
            used = indent;
        } else if gap > 0 {
            spans.push(Span::raw("   "));
            used += gap;
        }
        used += text.width();
        let level = classify(row.mean_ms, baseline);
        spans.push(Span::styled(
            text,
            Style::default().fg(stall_color(level, theme)).add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::from(spans));
    lines
}

/// The time series in two rows of blocks after its label.
fn timeline_lines(snapshot: &RhythmSnapshot, baseline: f64, lang: Lang, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    const LEVELS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let prefix = format!("{} ", Msg::RhythmTimeline.text(lang));
    let columns = width.saturating_sub(prefix.width()).max(8);
    let entries = fit_timeline(&timeline(&snapshot.words), columns);
    if entries.is_empty() {
        return Vec::new();
    }
    (0..2)
        .rev()
        .map(|row| {
            let label = if row == 1 { prefix.clone() } else { " ".repeat(prefix.width()) };
            let mut spans = vec![Span::styled(label, Style::default().fg(theme.muted))];
            spans.extend(entries.iter().map(|entry| match entry {
                TimelineEntry::Break => Span::raw(" "),
                TimelineEntry::Interval(ms) => {
                    let height = bar_height(*ms, baseline, 16).max(1);
                    let level = height.saturating_sub(row * 8).min(8);
                    Span::styled(LEVELS[level], Style::default().fg(stall_color(classify(*ms, baseline), theme)))
                }
            }));
            Line::from(spans)
        })
        .collect()
}

/// The live band of the rhythm goal (design 02 §3.6.2 3): the latest
/// `count` within-word intervals on the fixed scale of the baseline, a gap
/// at each word boundary and the stalls coloured. Empty before the baseline
/// is known.
pub fn band_spans(snapshot: &RhythmSnapshot, count: usize, theme: &Theme) -> Vec<Span<'static>> {
    let Some(baseline) = snapshot.baseline_ms() else {
        return Vec::new();
    };
    recent_timeline(&timeline(&snapshot.words), count)
        .into_iter()
        .map(|entry| match entry {
            TimelineEntry::Break => Span::raw(" "),
            TimelineEntry::Interval(ms) => Span::styled(
                bar_char(ms, baseline).to_string(),
                Style::default().fg(stall_color(classify(ms, baseline), theme)),
            ),
        })
        .collect()
}
