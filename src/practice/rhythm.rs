//! The rhythm practice (design 02 §3.6): type at your own pace and see where
//! you stalled, on the letters themselves.
//!
//! The metronome of earlier versions is gone. Every within-word interval is
//! compared with a **baseline interval** fixed when the session starts (the
//! median within-word interval of the latest sessions of the same language),
//! and an interval of [`SLOW_RATIO`] times the baseline or more is a slight
//! stall (yellow), one of [`STALL_RATIO`] times or more a stall (red). The
//! within-word intervals are those of `analysis::style` (the intervals behind
//! the rhythm grade's CV), read through
//! [`crate::analysis::style::session_interval_keys`]; the pause before a word
//! is never a stall.
//!
//! Everything here is a pure function of records, so the playing screen and
//! the result screen only lay out what these return.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::analysis::style::{IntervalKey, KeyInterval};
use crate::record::SessionRecord;

/// An interval this many times the baseline or more is a slight stall.
pub const SLOW_RATIO: f64 = 1.5;
/// An interval this many times the baseline or more is a stall.
pub const STALL_RATIO: f64 = 2.0;
/// A bar is full at this many times the baseline (the band, the review row
/// and the time series share the scale).
pub const BAR_TOP_RATIO: f64 = 2.5;
/// The baseline is the median within-word interval of this many latest
/// sessions of the same language (any mode).
pub const BASELINE_SESSIONS: usize = 10;
/// The earlier sessions give the baseline only with at least this many
/// within-word intervals.
pub const BASELINE_MIN_INTERVALS: usize = 30;
/// Without such a baseline the session's own median stands in once it has
/// this many within-word intervals; no stall is marked before that.
pub const SESSION_BASELINE_MIN_INTERVALS: usize = 8;
/// The result screen lists this many stalled transitions.
pub const TOP_STALLS: usize = 5;

/// Bar characters from the lowest to the full height.
pub const BAR_LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// How long an interval is against the baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StallLevel {
    /// Below [`SLOW_RATIO`] times the baseline.
    Even,
    /// [`SLOW_RATIO`] times the baseline or more (yellow).
    Slow,
    /// [`STALL_RATIO`] times the baseline or more (red).
    Stall,
}

/// Where the baseline came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaselineSource {
    /// The latest sessions of the same language, fixed for the session.
    History,
    /// This session's own median (too few earlier intervals); it follows the
    /// session as it grows.
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Baseline {
    pub ms: f64,
    pub source: BaselineSource,
}

/// The level of an interval of `ms` against a baseline of `baseline_ms`.
pub fn classify(ms: f64, baseline_ms: f64) -> StallLevel {
    if baseline_ms.is_nan() || baseline_ms <= 0.0 || !ms.is_finite() {
        return StallLevel::Even;
    }
    let ratio = ms / baseline_ms;
    if ratio >= STALL_RATIO {
        StallLevel::Stall
    } else if ratio >= SLOW_RATIO {
        StallLevel::Slow
    } else {
        StallLevel::Even
    }
}

/// The baseline from earlier sessions: the median of the within-word
/// intervals of the [`BASELINE_SESSIONS`] latest sessions of `language`
/// (`analysis::model::session_language`, any mode). `None` with fewer than
/// [`BASELINE_MIN_INTERVALS`] intervals. Read once when a session starts.
pub fn history_baseline(records: &[SessionRecord], language: &str) -> Option<f64> {
    let mut sessions = records
        .iter()
        .filter(|record| record.header.metrics_version > 0)
        .filter(|record| crate::analysis::model::session_language(record) == language)
        .collect::<Vec<_>>();
    sessions.sort_by(|left, right| right.header.started_at.cmp(&left.header.started_at));
    let mut intervals = sessions
        .into_iter()
        .take(BASELINE_SESSIONS)
        .flat_map(crate::analysis::style::within_word_intervals_ms)
        .collect::<Vec<_>>();
    if intervals.len() < BASELINE_MIN_INTERVALS {
        return None;
    }
    median(&mut intervals)
}

/// The baseline in use: the earlier sessions' one when there is one, else
/// the median of the session's own within-word intervals once there are
/// [`SESSION_BASELINE_MIN_INTERVALS`] of them.
pub fn effective_baseline(history: Option<f64>, session_intervals: &[f64]) -> Option<Baseline> {
    if let Some(ms) = history.filter(|ms| *ms > 0.0 && ms.is_finite()) {
        return Some(Baseline {
            ms,
            source: BaselineSource::History,
        });
    }
    if session_intervals.len() < SESSION_BASELINE_MIN_INTERVALS {
        return None;
    }
    median(&mut session_intervals.to_vec()).filter(|ms| *ms > 0.0).map(|ms| Baseline {
        ms,
        source: BaselineSource::Session,
    })
}

/// One typed word: its correct characters and the within-word interval
/// between each pair of neighbours.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WordRhythm {
    pub item_idx: u32,
    pub chars: Vec<char>,
    /// Each character's position in the item's target.
    pub positions: Vec<u32>,
    /// `gaps[i]` is the interval (ms) from `chars[i]` to `chars[i + 1]`;
    /// `None` where a mistype or Backspace came between them.
    pub gaps: Vec<Option<f64>>,
}

impl WordRhythm {
    /// The gap with the longest interval (the first of equal ones).
    pub fn longest_gap(&self) -> Option<usize> {
        self.gaps
            .iter()
            .enumerate()
            .filter_map(|(index, gap)| gap.map(|ms| (index, ms)))
            .max_by(|left, right| left.1.total_cmp(&right.1).then(right.0.cmp(&left.0)))
            .map(|(index, _)| index)
    }

    /// The highest level of the word's intervals.
    pub fn worst_level(&self, baseline_ms: f64) -> StallLevel {
        self.gaps
            .iter()
            .flatten()
            .map(|ms| classify(*ms, baseline_ms))
            .max()
            .unwrap_or(StallLevel::Even)
    }
}

/// The words of one item: a whitespace character ends a word and a
/// word-start interval begins one, so a sentence item splits into its words
/// and a word item is one word.
pub fn words_of_item(item_idx: u32, keys: &[IntervalKey]) -> Vec<WordRhythm> {
    let empty = || WordRhythm {
        item_idx,
        ..WordRhythm::default()
    };
    let mut words = Vec::new();
    let mut current = empty();
    for key in keys {
        let boundary = key.character.is_whitespace() || matches!(key.interval, KeyInterval::WordStart(_));
        if boundary && !current.chars.is_empty() {
            words.push(std::mem::replace(&mut current, empty()));
        }
        if key.character.is_whitespace() {
            continue;
        }
        if !current.chars.is_empty() {
            current.gaps.push(match key.interval {
                KeyInterval::WithinWord(ms) => Some(ms),
                KeyInterval::None | KeyInterval::WordStart(_) => None,
            });
        }
        current.chars.push(key.character);
        current.positions.push(key.pos);
    }
    if !current.chars.is_empty() {
        words.push(current);
    }
    words
}

/// Every typed word of `record` in typing order.
pub fn session_words(record: &SessionRecord) -> Vec<WordRhythm> {
    crate::analysis::style::session_interval_keys(record)
        .into_iter()
        .flat_map(|(item_idx, keys)| words_of_item(item_idx, &keys))
        .collect()
}

/// The within-word intervals of `words` in typing order (the same values as
/// `analysis::style::within_word_intervals_ms`).
pub fn session_intervals(words: &[WordRhythm]) -> Vec<f64> {
    words.iter().flat_map(|word| word.gaps.iter().flatten().copied()).collect()
}

/// A transition (`from` → `to`) whose interval reached [`SLOW_RATIO`] times
/// the baseline, with how often and how long on average.
#[derive(Clone, Debug, PartialEq)]
pub struct StalledTransition {
    pub from: char,
    pub to: char,
    pub count: u32,
    pub mean_ms: f64,
}

impl StalledTransition {
    pub fn label(&self) -> String {
        format!("{}→{}", self.from, self.to)
    }
}

/// The stalled transitions of `words`, most frequent first, then longest
/// mean first (then by the pair, so the order is stable).
pub fn stalled_transitions(words: &[WordRhythm], baseline_ms: f64) -> Vec<StalledTransition> {
    let mut sums = std::collections::BTreeMap::<(char, char), (u32, f64)>::new();
    for word in words {
        for (index, gap) in word.gaps.iter().enumerate() {
            let Some(ms) = *gap else { continue };
            if classify(ms, baseline_ms) >= StallLevel::Slow {
                let entry = sums.entry((word.chars[index], word.chars[index + 1])).or_default();
                entry.0 += 1;
                entry.1 += ms;
            }
        }
    }
    let mut rows = sums
        .into_iter()
        .map(|((from, to), (count, total))| StalledTransition {
            from,
            to,
            count,
            mean_ms: total / f64::from(count),
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(right.mean_ms.total_cmp(&left.mean_ms))
            .then((left.from, left.to).cmp(&(right.from, right.to)))
    });
    rows
}

/// One column of the time series of intervals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimelineEntry {
    Interval(f64),
    /// A word boundary.
    Break,
}

/// The within-word intervals of `words` in typing order with a break between
/// words (a word without intervals adds nothing).
pub fn timeline(words: &[WordRhythm]) -> Vec<TimelineEntry> {
    let mut entries = Vec::new();
    for word in words {
        let mut intervals = word.gaps.iter().flatten().copied().peekable();
        if intervals.peek().is_none() {
            continue;
        }
        if !entries.is_empty() {
            entries.push(TimelineEntry::Break);
        }
        entries.extend(intervals.map(TimelineEntry::Interval));
    }
    entries
}

/// The time series in at most `width` columns. When it is wider, the breaks
/// are dropped and, if still too wide, the intervals are put into `width`
/// equal runs, each shown by its largest interval (so no stall disappears).
pub fn fit_timeline(entries: &[TimelineEntry], width: usize) -> Vec<TimelineEntry> {
    if entries.len() <= width {
        return entries.to_vec();
    }
    let intervals = entries
        .iter()
        .filter_map(|entry| match entry {
            TimelineEntry::Interval(ms) => Some(*ms),
            TimelineEntry::Break => None,
        })
        .collect::<Vec<_>>();
    if intervals.len() <= width {
        return intervals.into_iter().map(TimelineEntry::Interval).collect();
    }
    (0..width)
        .map(|column| {
            let start = column * intervals.len() / width;
            let end = ((column + 1) * intervals.len() / width).max(start + 1);
            TimelineEntry::Interval(intervals[start..end].iter().copied().fold(f64::NEG_INFINITY, f64::max))
        })
        .collect()
}

/// The last `count` intervals of the time series with the breaks among them
/// (the live band of the rhythm goal).
pub fn recent_timeline(entries: &[TimelineEntry], count: usize) -> Vec<TimelineEntry> {
    let mut seen = 0;
    let mut start = entries.len();
    while start > 0 && seen < count {
        start -= 1;
        if matches!(entries[start], TimelineEntry::Interval(_)) {
            seen += 1;
        }
    }
    entries[start..]
        .iter()
        .copied()
        .skip_while(|entry| *entry == TimelineEntry::Break)
        .collect()
}

/// The bar of an interval on the shared scale ([`BAR_TOP_RATIO`] times the
/// baseline is full).
pub fn bar_char(ms: f64, baseline_ms: f64) -> char {
    BAR_LEVELS[bar_height(ms, baseline_ms, BAR_LEVELS.len() - 1)]
}

/// The height of an interval in `0..=steps` on the shared scale.
pub fn bar_height(ms: f64, baseline_ms: f64, steps: usize) -> usize {
    if baseline_ms.is_nan() || baseline_ms <= 0.0 || !ms.is_finite() {
        return 0;
    }
    ((ms / (baseline_ms * BAR_TOP_RATIO)) * steps as f64).round().clamp(0.0, steps as f64) as usize
}

/// Whether the cursor shows a live stall (§3.6.2 5): inside a word, the time
/// since the last keystroke has reached [`SLOW_RATIO`] times the baseline.
pub fn live_stall(baseline_ms: Option<f64>, since_last_key_ms: f64, inside_word: bool) -> bool {
    inside_word && baseline_ms.is_some_and(|baseline| baseline > 0.0 && since_last_key_ms >= baseline * SLOW_RATIO)
}

/// The review row of a word laid out in `width` columns: the letters with
/// one column between neighbours and the bars of the intervals in those
/// columns. A label (the kana of a Japanese word) goes before the letters
/// and a note (the longest interval) after them, each two columns apart.
/// When the row is too narrow the label goes first, then the letters are cut
/// to a window around the longest interval (`…` marks a cut side), then the
/// note goes.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewLayout {
    pub show_label: bool,
    pub show_note: bool,
    /// The letter row without label or note.
    pub letters: String,
    /// Each interval's bar: its column in `letters`, the bar and its level.
    pub bars: Vec<(usize, char, StallLevel)>,
}

impl ReviewLayout {
    /// Columns of the letters.
    pub fn letters_width(&self) -> usize {
        UnicodeWidthStr::width(self.letters.as_str())
    }

    /// Columns of the whole row with the label and note it shows.
    pub fn width(&self, label_width: usize, note_width: usize) -> usize {
        self.letters_width() + if self.show_label { label_width + 2 } else { 0 } + if self.show_note { note_width + 2 } else { 0 }
    }
}

pub fn review_layout(word: &WordRhythm, baseline_ms: Option<f64>, label_width: usize, note_width: usize, width: usize) -> ReviewLayout {
    let count = word.chars.len();
    let char_width = |index: usize| UnicodeWidthChar::width(word.chars[index]).unwrap_or(1).max(1);
    // Columns of the letters `start..end` with the cut marks.
    let span_width = |start: usize, end: usize| -> usize {
        let letters = (start..end).map(char_width).sum::<usize>() + (end - start).saturating_sub(1);
        letters + if start > 0 { 2 } else { 0 } + if end < count { 2 } else { 0 }
    };
    let extra = |label: bool, note: bool| -> usize {
        (if label && label_width > 0 { label_width + 2 } else { 0 }) + if note && note_width > 0 { note_width + 2 } else { 0 }
    };
    let full = span_width(0, count);
    let (mut show_label, mut show_note) = (label_width > 0, note_width > 0);
    let mut range = 0..count;
    if full + extra(show_label, show_note) > width {
        show_label = false;
        if full + extra(false, show_note) > width {
            // A window around the longest interval (both of its letters).
            let (first, last) = word.longest_gap().map_or((0, count.min(1)), |gap| (gap, gap + 2));
            let fits = |start: usize, end: usize, note: bool| span_width(start, end) + extra(false, note) <= width;
            if !fits(first, last, show_note) {
                show_note = false;
            }
            let (mut start, mut end) = (first, last.min(count));
            loop {
                let mut grown = false;
                if end < count && fits(start, end + 1, show_note) {
                    end += 1;
                    grown = true;
                }
                if start > 0 && fits(start - 1, end, show_note) {
                    start -= 1;
                    grown = true;
                }
                if !grown {
                    break;
                }
            }
            range = start..end;
        }
    }
    let mut letters = String::new();
    let mut bars = Vec::new();
    if range.start > 0 {
        letters.push_str("… ");
    }
    let mut column = UnicodeWidthStr::width(letters.as_str());
    for index in range.clone() {
        if index > range.start {
            if let (Some(Some(ms)), Some(baseline)) = (word.gaps.get(index - 1), baseline_ms) {
                bars.push((column, bar_char(*ms, baseline), classify(*ms, baseline)));
            }
            letters.push(' ');
            column += 1;
        }
        letters.push(word.chars[index]);
        column += char_width(index);
    }
    if range.end < count {
        letters.push_str(" …");
    }
    ReviewLayout {
        show_label,
        show_note,
        letters,
        bars,
    }
}

/// What the rhythm practice keeps during a session: the baselines of the
/// earlier sessions (read once at the start) and the latest measurement.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RhythmLive {
    /// [`history_baseline`] of English and of Japanese sessions.
    pub history_en: Option<f64>,
    pub history_ja: Option<f64>,
    pub snapshot: RhythmSnapshot,
}

/// The session so far as the rhythm practice sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RhythmSnapshot {
    pub words: Vec<WordRhythm>,
    pub intervals: Vec<f64>,
    pub baseline: Option<Baseline>,
    /// The item that was finished last, if any.
    pub last_done_item: Option<u32>,
}

impl RhythmLive {
    /// Read the baselines from the records loaded when the session starts.
    pub fn new(records: &[SessionRecord]) -> Self {
        Self {
            history_en: history_baseline(records, "en"),
            history_ja: history_baseline(records, "ja"),
            snapshot: RhythmSnapshot::default(),
        }
    }

    /// Measure the session so far (after a keystroke, and once at the end).
    /// The baseline of the earlier sessions does not move; only the
    /// session's own median, when it stands in, follows the session.
    pub fn update(&mut self, record: &SessionRecord) {
        let history = match crate::analysis::model::session_language(record) {
            "ja" => self.history_ja,
            _ => self.history_en,
        };
        let words = session_words(record);
        let intervals = session_intervals(&words);
        self.snapshot = RhythmSnapshot {
            baseline: effective_baseline(history, &intervals),
            last_done_item: record.log.items.iter().rev().find(|item| item.done_us.is_some()).map(|item| item.idx),
            words,
            intervals,
        };
    }
}

impl RhythmSnapshot {
    pub fn baseline_ms(&self) -> Option<f64> {
        self.baseline.map(|baseline| baseline.ms)
    }

    /// The word the review row shows: the last word of the item finished
    /// last (kept until the next one is finished).
    pub fn review_word(&self) -> Option<&WordRhythm> {
        let item = self.last_done_item?;
        self.words.iter().rev().find(|word| word.item_idx == item)
    }

    /// Stall marks of item `item_idx`: the position of the character typed
    /// after each interval of [`SLOW_RATIO`] times the baseline or more.
    pub fn stall_marks(&self, item_idx: u32) -> Vec<(usize, StallLevel)> {
        let Some(baseline) = self.baseline_ms() else {
            return Vec::new();
        };
        self.words
            .iter()
            .filter(|word| word.item_idx == item_idx)
            .flat_map(|word| {
                word.gaps.iter().enumerate().filter_map(move |(index, gap)| {
                    let level = classify((*gap)?, baseline);
                    (level >= StallLevel::Slow).then_some((word.positions[index + 1] as usize, level))
                })
            })
            .collect()
    }
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    })
}
