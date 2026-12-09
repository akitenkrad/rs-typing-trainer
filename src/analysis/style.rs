//! Typing-style metrics derived from word boundaries and key releases.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::analysis::model::PlayerModel;
use crate::engine::session::{KeystrokeKind, KeystrokeLog};
use crate::record::SessionRecord;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WordStartMetric {
    pub start_median_ms: f64,
    pub internal_median_ms: f64,
    pub ratio: f64,
    pub n: u64,
    pub internal_n: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WordTiming {
    pub word: String,
    pub n: u64,
    pub observed_ms: f64,
    pub predicted_ms: f64,
    pub ratio: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RolloverMetric {
    pub rate: f64,
    pub comparable_pairs: u64,
    pub overlap_pairs: u64,
    pub overlap_median_ms: f64,
    pub overlap_p90_ms: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RhythmBreakdown {
    pub within_word_cv: Option<f64>,
    pub between_word_cv: Option<f64>,
    pub within_word_n: u64,
    pub between_word_n: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TypingStyleDiagnosis {
    pub word_start: Option<WordStartMetric>,
    /// Sorted from the strongest chunking (smallest ratio) to the weakest.
    pub words: Vec<WordTiming>,
    pub rollover: Option<RolloverMetric>,
    pub rhythm: RhythmBreakdown,
}

#[derive(Clone, Copy)]
struct TimedChar<'a> {
    key: &'a KeystrokeLog,
    character: char,
}

pub fn diagnose_style(records: &[SessionRecord], model: &PlayerModel) -> TypingStyleDiagnosis {
    let mut starts = Vec::new();
    let mut between_words = Vec::new();
    let mut internal = Vec::new();
    let mut word_samples = BTreeMap::<String, Vec<(f64, f64)>>::new();
    for record in records.iter().filter(|record| record.header.metrics_version > 0) {
        for item in &record.log.items {
            let keys = correct_chars(record, item.idx);

            let (item_starts, item_internal) = item_intervals(&keys);
            between_words.extend_from_slice(&item_starts);
            starts.extend(item_starts);
            internal.extend(item_internal);

            if !item.text.chars().any(char::is_whitespace)
                && keys.len() >= 2
                && record
                    .log
                    .keystrokes
                    .iter()
                    .filter(|key| key.item_idx == item.idx && key.kind == KeystrokeKind::Char)
                    .all(|key| key.correct)
            {
                let observed = keys.last().unwrap().key.t_us.saturating_sub(keys.first().unwrap().key.t_us) as f64 / 1_000.0;
                let predicted = keys
                    .windows(2)
                    .map(|pair| {
                        model
                            .transition(&pair[0].character.to_string(), &pair[1].character.to_string())
                            .map_or(model.personal_iki_median_ms, |row| row.estimated_iki_ms)
                    })
                    .sum::<f64>();
                if predicted > 0.0 {
                    word_samples.entry(item.text.clone()).or_default().push((observed, predicted));
                }
            }
        }
    }
    let word_start = word_start_of(&mut starts, &mut internal);
    let mut words = word_samples
        .into_iter()
        .filter(|(_, values)| values.len() >= 3)
        .filter_map(|(word, values)| {
            let mut observed = values.iter().map(|value| value.0).collect::<Vec<_>>();
            let mut predicted = values.iter().map(|value| value.1).collect::<Vec<_>>();
            let observed_ms = median(&mut observed)?;
            let predicted_ms = median(&mut predicted)?;
            (predicted_ms > 0.0).then_some(WordTiming {
                word,
                n: values.len() as u64,
                observed_ms,
                predicted_ms,
                ratio: observed_ms / predicted_ms,
            })
        })
        .collect::<Vec<_>>();
    words.sort_by(|left, right| left.ratio.total_cmp(&right.ratio).then_with(|| left.word.cmp(&right.word)));
    TypingStyleDiagnosis {
        word_start,
        words,
        rollover: rollover_metric(records),
        rhythm: RhythmBreakdown {
            within_word_cv: coefficient_of_variation(&internal),
            between_word_cv: coefficient_of_variation(&between_words),
            within_word_n: internal.len() as u64,
            between_word_n: between_words.len() as u64,
        },
    }
}

/// The word-start metric from the word-start and within-word intervals.
fn word_start_of(starts: &mut [f64], internal: &mut [f64]) -> Option<WordStartMetric> {
    match (median(starts), median(internal)) {
        (Some(start), Some(inside)) if inside > 0.0 => Some(WordStartMetric {
            start_median_ms: start,
            internal_median_ms: inside,
            ratio: start / inside,
            n: starts.len() as u64,
            internal_n: internal.len() as u64,
        }),
        _ => None,
    }
}

/// Word-start and within-word intervals (ms) of `records` in typing order:
/// the intervals behind `word_start` of [`diagnose_style`] (MYTASK-3641).
pub fn word_intervals_ms(records: &[SessionRecord]) -> (Vec<f64>, Vec<f64>) {
    let mut starts = Vec::new();
    let mut internal = Vec::new();
    for record in records.iter().filter(|record| record.header.metrics_version > 0) {
        for item in &record.log.items {
            let (item_starts, item_internal) = item_intervals(&correct_chars(record, item.idx));
            starts.extend(item_starts);
            internal.extend(item_internal);
        }
    }
    (starts, internal)
}

/// The word-start part of [`diagnose_style`] alone. It needs no player
/// model, so a live display can follow it keystroke by keystroke
/// (MYTASK-3641).
pub fn word_start_metric(records: &[SessionRecord]) -> Option<WordStartMetric> {
    let (starts, internal) = word_intervals_ms(records);
    word_start_from(&starts, &internal)
}

/// The word-start metric of intervals from [`word_intervals_ms`].
pub fn word_start_from(starts: &[f64], internal: &[f64]) -> Option<WordStartMetric> {
    word_start_of(&mut starts.to_vec(), &mut internal.to_vec())
}

/// The interval that ends at one correct character of an item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyInterval {
    /// No interval: the item's first character, a character after a mistype
    /// or Backspace (a gap in `seq`), or a whitespace character.
    None,
    /// From the space after the previous word to this word's first letter.
    WordStart(f64),
    /// From the previous letter of the same word (the within-word IKI).
    WithinWord(f64),
}

/// One correct character of an item with the interval that ends at it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntervalKey {
    pub character: char,
    /// The character's position in the item's target (`KeystrokeLog::pos`).
    pub pos: u32,
    pub interval: KeyInterval,
}

/// Every correct character of one item with the interval ending at it, in
/// typing order. This is the one definition of the word-start and
/// within-word intervals; [`word_intervals_ms`], [`within_word_intervals_ms`]
/// and [`rhythm_breakdown`] read it.
fn interval_keys(keys: &[TimedChar<'_>]) -> Vec<IntervalKey> {
    let mut result = Vec::with_capacity(keys.len());
    // The word-start interval runs from the space to the next word's first
    // letter, so it is one keystroke interval like the within-word IKI it is
    // divided by (the grade scale puts S at a ratio of 1.0).
    let mut last_nonspace = None::<TimedChar<'_>>;
    let mut space_after_word = None::<TimedChar<'_>>;
    let mut previous_seq = None::<u32>;
    for key in keys {
        // An interval that spans a mistype or Backspace includes the correction,
        // not an inter-key interval, so start over after any gap in `seq`.
        if previous_seq.is_some_and(|seq| key.key.seq != seq + 1) {
            last_nonspace = None;
            space_after_word = None;
        }
        previous_seq = Some(key.key.seq);
        let mut interval = KeyInterval::None;
        if key.character.is_whitespace() {
            if last_nonspace.is_some() {
                space_after_word = Some(*key);
            }
        } else {
            if let Some(space) = space_after_word {
                interval = KeyInterval::WordStart(key.key.t_us.saturating_sub(space.key.t_us) as f64 / 1_000.0);
            } else if let Some(previous) = last_nonspace {
                interval = KeyInterval::WithinWord(key.key.t_us.saturating_sub(previous.key.t_us) as f64 / 1_000.0);
            }
            last_nonspace = Some(*key);
            space_after_word = None;
        }
        result.push(IntervalKey {
            character: key.character,
            pos: key.key.pos,
            interval,
        });
    }
    result
}

/// Word-start and within-word intervals (ms) of one item's correct
/// characters, in typing order.
fn item_intervals(keys: &[TimedChar<'_>]) -> (Vec<f64>, Vec<f64>) {
    let mut starts = Vec::new();
    let mut internal = Vec::new();
    for key in interval_keys(keys) {
        match key.interval {
            KeyInterval::None => {}
            KeyInterval::WordStart(ms) => starts.push(ms),
            KeyInterval::WithinWord(ms) => internal.push(ms),
        }
    }
    (starts, internal)
}

/// The correct characters of item `item_idx` of `record` with the interval
/// ending at each, in typing order (the rhythm practice's view of the
/// within-word intervals, `practice::rhythm`). Empty for a record without
/// keystroke metrics.
pub fn item_interval_keys(record: &SessionRecord, item_idx: u32) -> Vec<IntervalKey> {
    if record.header.metrics_version <= 0 {
        return Vec::new();
    }
    interval_keys(&correct_chars(record, item_idx))
}

/// Within-word intervals (ms) of one session in typing order: consecutive
/// correct characters of a word, never across a mistype or Backspace (a gap
/// in `seq`, MYTASK-3617). These are the intervals behind
/// `RhythmBreakdown::within_word_cv` of [`diagnose_style`].
pub fn within_word_intervals_ms(record: &SessionRecord) -> Vec<f64> {
    if record.header.metrics_version <= 0 {
        return Vec::new();
    }
    record
        .log
        .items
        .iter()
        .flat_map(|item| item_intervals(&correct_chars(record, item.idx)).1)
        .collect()
}

/// The rhythm part of [`diagnose_style`] alone. It needs no player model, so
/// a live display can follow it keystroke by keystroke (MYTASK-3633).
pub fn rhythm_breakdown(records: &[SessionRecord]) -> RhythmBreakdown {
    let mut between_words = Vec::new();
    let mut internal = Vec::new();
    for record in records.iter().filter(|record| record.header.metrics_version > 0) {
        for item in &record.log.items {
            let (starts, inside) = item_intervals(&correct_chars(record, item.idx));
            between_words.extend(starts);
            internal.extend(inside);
        }
    }
    RhythmBreakdown {
        within_word_cv: coefficient_of_variation(&internal),
        between_word_cv: coefficient_of_variation(&between_words),
        within_word_n: internal.len() as u64,
        between_word_n: between_words.len() as u64,
    }
}

/// [`item_interval_keys`] of every item of `record` in log order, read in
/// one pass over the keystrokes (a live display calls it on every
/// keystroke).
pub fn session_interval_keys(record: &SessionRecord) -> Vec<(u32, Vec<IntervalKey>)> {
    if record.header.metrics_version <= 0 {
        return Vec::new();
    }
    let mut by_item = BTreeMap::<u32, Vec<TimedChar<'_>>>::new();
    for key in &record.log.keystrokes {
        if let Some(timed) = timed_char(key) {
            by_item.entry(key.item_idx).or_default().push(timed);
        }
    }
    record
        .log
        .items
        .iter()
        .map(|item| (item.idx, by_item.remove(&item.idx).map(|keys| interval_keys(&keys)).unwrap_or_default()))
        .collect()
}

fn timed_char(key: &KeystrokeLog) -> Option<TimedChar<'_>> {
    if key.kind != KeystrokeKind::Char || !key.correct {
        return None;
    }
    let mut characters = key.expected.as_deref()?.chars();
    let character = characters.next()?;
    characters.next().is_none().then_some(TimedChar { key, character })
}

fn correct_chars(record: &SessionRecord, item_idx: u32) -> Vec<TimedChar<'_>> {
    record
        .log
        .keystrokes
        .iter()
        .filter(|key| key.item_idx == item_idx)
        .filter_map(timed_char)
        .collect()
}

/// The rollover part of [`diagnose_style`]: overlapping key pairs among the
/// pairs whose first key has a release time (MYTASK-3641 reads it live).
pub fn rollover_metric(records: &[SessionRecord]) -> Option<RolloverMetric> {
    let mut comparable = 0_u64;
    let mut overlaps = Vec::new();
    for record in records
        .iter()
        .filter(|record| record.header.metrics_version > 0 && record.header.release_events)
    {
        for item in &record.log.items {
            let keys = record
                .log
                .keystrokes
                .iter()
                .filter(|key| key.item_idx == item.idx && key.kind == KeystrokeKind::Char)
                .collect::<Vec<_>>();
            for pair in keys.windows(2) {
                let Some(released) = pair[0].release_us else { continue };
                comparable += 1;
                if pair[1].t_us < released {
                    overlaps.push(released.saturating_sub(pair[1].t_us) as f64 / 1_000.0);
                }
            }
        }
    }
    if comparable == 0 {
        return None;
    }
    let overlap_pairs = overlaps.len() as u64;
    let overlap_median_ms = median(&mut overlaps).unwrap_or(0.0);
    let overlap_p90_ms = percentile(&mut overlaps, 0.9).unwrap_or(0.0);
    Some(RolloverMetric {
        rate: overlap_pairs as f64 / comparable as f64,
        comparable_pairs: comparable,
        overlap_pairs,
        overlap_median_ms,
        overlap_p90_ms,
    })
}

fn coefficient_of_variation(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    if mean <= 0.0 {
        return None;
    }
    let variance = values.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / values.len() as f64;
    Some(variance.sqrt() / mean)
}

fn median(values: &mut [f64]) -> Option<f64> {
    percentile(values, 0.5)
}

fn percentile(values: &mut [f64], fraction: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let position = (values.len() - 1) as f64 * fraction;
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    if lower == upper {
        Some(values[lower])
    } else {
        let weight = position - lower as f64;
        Some(values[lower] * (1.0 - weight) + values[upper] * weight)
    }
}
