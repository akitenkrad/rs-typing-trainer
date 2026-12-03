//! Checks LLM-generated Japanese pilot data (sentences, phrases, passages)
//! against the bundled-data conditions and IPADIC readings, and measures near
//! duplicates, phrasing bias, and character and sound statistics.
//!
//! The format and reading rules are the ones the generator applies to the
//! bundled data; this module only calls them and never re-implements them.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use flate2::read::GzDecoder;
use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;

use crate::generate::{
    IpadicFields, PhraseProblem, ReadToken, SentenceProblem, generated_sentence_text_problems, ipadic_read_tokens, phrase_readings_match,
    phrase_row_problems, sentence_reading_problems,
};
use crate::katakana_to_hiragana;
use crate::passage::{JA_PASSAGE_MAX_CHARS, JA_PASSAGE_MAX_SENTENCES, JA_PASSAGE_MIN_SENTENCES};

/// Character 3-gram Jaccard coefficient at or above which two texts are near duplicates.
pub const NEAR_DUPLICATE_THRESHOLD: f64 = 0.5;
/// Written to `watch_phrases.txt` when the file does not exist.
pub const DEFAULT_WATCH_PHRASES: [&str; 8] = ["ふと", "静かに", "どこか", "のだった", "ような気がした", "そっと", "やがて", "ゆっくりと"];
/// Name of the watch list inside the generated directory.
pub const WATCH_PHRASES_FILE: &str = "watch_phrases.txt";
/// Most near-duplicate partners written per report row.
const MAX_PARTNERS_SHOWN: usize = 5;
/// Rows in each top-N table of the summary.
const TOP_N: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PilotKind {
    Sentence,
    Phrase,
    Passage,
}

impl PilotKind {
    pub const ALL: [PilotKind; 3] = [PilotKind::Sentence, PilotKind::Phrase, PilotKind::Passage];

    pub fn label(self) -> &'static str {
        match self {
            PilotKind::Sentence => "短文",
            PilotKind::Phrase => "句",
            PilotKind::Passage => "段落",
        }
    }

    pub fn file_name(self) -> &'static str {
        match self {
            PilotKind::Sentence => "pilot_sentences.tsv",
            PilotKind::Phrase => "pilot_phrases.tsv",
            PilotKind::Passage => "pilot_passages.tsv",
        }
    }
}

/// One row of a pilot TSV (`text<TAB>reading<TAB>setting_id`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PilotRow {
    pub kind: PilotKind,
    /// 1-based line number in its file.
    pub line: usize,
    /// Sentence or passage text, or phrase surface. The whole line when malformed.
    pub text: String,
    pub reading: String,
    pub setting_id: String,
    /// The line did not have exactly three fields.
    pub malformed: bool,
}

/// A `tier=core` row of the bundled data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreRow {
    pub text: String,
    pub reading: String,
}

#[derive(Clone, Debug, Default)]
pub struct PilotInputs {
    pub rows: Vec<PilotRow>,
    /// Kinds whose pilot file does not exist.
    pub missing_files: Vec<PilotKind>,
    pub core_sentences: Vec<CoreRow>,
    pub core_phrases: Vec<CoreRow>,
    pub watch_phrases: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingMatch {
    Match,
    Mismatch,
    /// IPADIC gives `*` for at least one token.
    Unreadable,
    /// The row is malformed, so no reading was compared.
    NotChecked,
}

impl ReadingMatch {
    pub fn label(self) -> &'static str {
        match self {
            ReadingMatch::Match => "一致",
            ReadingMatch::Mismatch => "不一致",
            ReadingMatch::Unreadable => "IPADICで読めない",
            ReadingMatch::NotChecked => "未検査",
        }
    }
}

/// One reason a row fails the format conditions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatFailure {
    /// Counting key, such as `字数` or `使えない文字`.
    pub category: &'static str,
    /// The category with its detail, such as `字数(48)` or `第2文: 使えない文字(ー)`.
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NearDuplicate {
    pub partner: String,
    pub jaccard: f64,
    /// The partner is a bundled core row rather than another generated row.
    pub core: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PilotItem {
    pub row: PilotRow,
    pub failures: Vec<FormatFailure>,
    /// IPADIC reading; a token IPADIC cannot read is written `[surface:*]`.
    pub ipadic_reading: String,
    pub reading_match: ReadingMatch,
    /// Where the readings differ, by IPADIC token; empty when they match.
    pub reading_diff: String,
    pub near_duplicates: Vec<NearDuplicate>,
}

impl PilotItem {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Which population a set of statistics describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StatGroup {
    Generated(PilotKind),
    CoreSentences,
    CorePhrases,
}

impl StatGroup {
    pub fn label(self) -> &'static str {
        match self {
            StatGroup::Generated(kind) => kind.label(),
            StatGroup::CoreSentences => "core 短文（青空文庫）",
            StatGroup::CorePhrases => "core 句",
        }
    }
}

/// Phrasing and character statistics of one population.
///
/// A unit is a sentence: a short sentence, one `。`-terminated sentence of a
/// passage, or a phrase.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupStats {
    pub units: usize,
    /// Units ending with `。` and having at least one morpheme before it.
    pub units_with_ending: usize,
    /// Watch phrase → units containing it.
    pub watch: BTreeMap<String, usize>,
    /// Last two morphemes before the final `。` → units.
    pub endings: BTreeMap<String, usize>,
    /// Adverb surface → units containing it.
    pub adverbs: BTreeMap<String, usize>,
    /// Morphemes other than symbols.
    pub tokens: usize,
    pub adverb_tokens: usize,
    /// Text characters other than `、。「」！？` and whitespace.
    pub text_chars: usize,
    pub kanji: usize,
    /// Reading characters other than `、。「」！？` and whitespace.
    pub reading_chars: usize,
    /// Morae written with a small `ゃゅょぁぃぅぇぉゎ`.
    pub youon: usize,
    pub sokuon: usize,
    pub hatsuon: usize,
}

#[derive(Clone, Debug)]
pub struct PilotAnalysis {
    pub items: Vec<PilotItem>,
    pub missing_files: Vec<PilotKind>,
    pub watch_phrases: Vec<String>,
    pub stats: BTreeMap<StatGroup, GroupStats>,
    /// Near-duplicate pairs among generated rows, keyed by the two kinds (sorted).
    pub generated_pairs: BTreeMap<(PilotKind, PilotKind), usize>,
    /// Near-duplicate pairs between generated rows of a kind and core rows.
    pub core_pairs: BTreeMap<PilotKind, usize>,
}

#[derive(Clone, Debug)]
pub struct CheckOptions {
    /// Directory holding `pilot_*.tsv` and `watch_phrases.txt`.
    pub generated: PathBuf,
    /// Bundled data directory holding `ja_sentences.tsv.gz` and `ja_phrases.tsv.gz`.
    pub data: PathBuf,
    /// Directory receiving `pilot_report.tsv` and `pilot_summary.md`.
    pub out: PathBuf,
}

#[derive(Clone, Debug)]
pub struct CheckReport {
    pub items: usize,
    pub passed: usize,
    pub missing_files: Vec<PilotKind>,
    pub watch_list_created: bool,
    pub report_path: PathBuf,
    pub summary_path: PathBuf,
}

/// Reads the pilot files and the bundled core rows, analyses them, and writes
/// `pilot_report.tsv` and `pilot_summary.md`. Creates `watch_phrases.txt`
/// with [`DEFAULT_WATCH_PHRASES`] when it is missing. Nothing else is written.
pub fn check_generated(options: &CheckOptions) -> Result<CheckReport> {
    let watch_path = options.generated.join(WATCH_PHRASES_FILE);
    let watch_list_created = !watch_path.exists();
    if watch_list_created {
        let content = DEFAULT_WATCH_PHRASES.iter().map(|phrase| format!("{phrase}\n")).collect::<String>();
        fs::write(&watch_path, content).with_context(|| format!("failed to write {}", watch_path.display()))?;
    }
    let watch_source = fs::read_to_string(&watch_path).with_context(|| format!("failed to read {}", watch_path.display()))?;

    let mut inputs = PilotInputs {
        watch_phrases: parse_watch_phrases(&watch_source),
        ..PilotInputs::default()
    };
    for kind in PilotKind::ALL {
        let path = options.generated.join(kind.file_name());
        if !path.exists() {
            inputs.missing_files.push(kind);
            continue;
        }
        let source = fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
        inputs.rows.extend(parse_pilot_rows(kind, &source));
    }
    inputs.core_sentences = core_rows(&read_gzip(&options.data.join("ja_sentences.tsv.gz"))?);
    inputs.core_phrases = core_rows(&read_gzip(&options.data.join("ja_phrases.tsv.gz"))?);

    let analysis = analyze(&inputs)?;
    fs::create_dir_all(&options.out).with_context(|| format!("failed to create {}", options.out.display()))?;
    let report_path = options.out.join("pilot_report.tsv");
    let summary_path = options.out.join("pilot_summary.md");
    fs::write(&report_path, render_report(&analysis)).with_context(|| format!("failed to write {}", report_path.display()))?;
    fs::write(&summary_path, render_summary(&analysis)).with_context(|| format!("failed to write {}", summary_path.display()))?;
    Ok(CheckReport {
        items: analysis.items.len(),
        passed: analysis.items.iter().filter(|item| item.passed()).count(),
        missing_files: analysis.missing_files.clone(),
        watch_list_created,
        report_path,
        summary_path,
    })
}

/// One phrase per line; blank lines and lines starting with `#` are ignored.
pub fn parse_watch_phrases(source: &str) -> Vec<String> {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// Parses a pilot TSV without a header. Blank lines are skipped; a line
/// without exactly three fields becomes a malformed row.
pub fn parse_pilot_rows(kind: PilotKind, source: &str) -> Vec<PilotRow> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            let fields = line.split('\t').collect::<Vec<_>>();
            if fields.len() == 3 {
                PilotRow {
                    kind,
                    line: index + 1,
                    text: fields[0].to_owned(),
                    reading: fields[1].to_owned(),
                    setting_id: fields[2].to_owned(),
                    malformed: false,
                }
            } else {
                PilotRow {
                    kind,
                    line: index + 1,
                    text: line.replace('\t', " "),
                    reading: String::new(),
                    setting_id: String::new(),
                    malformed: true,
                }
            }
        })
        .collect()
}

/// The `tier=core` rows of a bundled TSV whose first two fields are text and
/// reading and whose last field is the tier.
pub fn core_rows(source: &str) -> Vec<CoreRow> {
    source
        .lines()
        .filter_map(|line| {
            let fields = line.split('\t').collect::<Vec<_>>();
            (fields.len() >= 3 && fields.last() == Some(&"core")).then(|| CoreRow {
                text: fields[0].to_owned(),
                reading: fields[1].to_owned(),
            })
        })
        .collect()
}

fn read_gzip(path: &Path) -> Result<String> {
    let mut content = String::new();
    GzDecoder::new(File::open(path).with_context(|| format!("failed to open {}", path.display()))?)
        .read_to_string(&mut content)
        .with_context(|| format!("failed to read {}", path.display()))?;
    Ok(content)
}

/// Runs every check over in-memory inputs with the embedded IPADIC.
pub fn analyze(inputs: &PilotInputs) -> Result<PilotAnalysis> {
    let dictionary = load_dictionary("embedded://ipadic").context("failed to load embedded IPADIC")?;
    let segmenter = Segmenter::new(Mode::Normal, dictionary, None);
    let fields = IpadicFields::from_segmenter(&segmenter)?;

    let mut items = Vec::with_capacity(inputs.rows.len());
    let mut units_per_item = Vec::with_capacity(inputs.rows.len());
    let mut phrase_surfaces = BTreeSet::new();
    let mut phrase_readings = BTreeSet::new();
    for row in &inputs.rows {
        let mut failures = format_failures(row);
        if row.kind == PilotKind::Phrase && !row.malformed {
            if !phrase_surfaces.insert(row.text.clone()) {
                failures.push(simple_failure("表記の重複"));
            }
            if !phrase_readings.insert(row.reading.clone()) {
                failures.push(simple_failure("読みの重複"));
            }
        }
        let units = read_units(row, &segmenter, fields)?;
        let tokens = units.iter().flat_map(|(_, tokens)| tokens.iter().cloned()).collect::<Vec<_>>();
        let (ipadic_reading, reading_match, reading_diff) = compare_reading(row, &tokens);
        items.push(PilotItem {
            row: row.clone(),
            failures,
            ipadic_reading,
            reading_match,
            reading_diff,
            near_duplicates: Vec::new(),
        });
        units_per_item.push(units);
    }

    let (generated_pairs, core_pairs) = find_near_duplicates(&mut items, &inputs.core_sentences, &inputs.core_phrases);

    let mut stats = BTreeMap::new();
    for kind in PilotKind::ALL {
        let mut group = GroupStats::default();
        for (item, units) in items.iter().zip(&units_per_item).filter(|(item, _)| item.row.kind == kind) {
            accumulate_units(&mut group, units, &inputs.watch_phrases);
            accumulate_chars(&mut group, &item.row.text, &item.row.reading);
        }
        stats.insert(StatGroup::Generated(kind), group);
    }
    for (group_key, rows) in [
        (StatGroup::CoreSentences, &inputs.core_sentences),
        (StatGroup::CorePhrases, &inputs.core_phrases),
    ] {
        let mut group = GroupStats::default();
        for row in rows {
            let tokens = ipadic_read_tokens(&row.text, &segmenter, fields, true)?;
            accumulate_units(&mut group, &[(row.text.clone(), tokens)], &inputs.watch_phrases);
            accumulate_chars(&mut group, &row.text, &row.reading);
        }
        stats.insert(group_key, group);
    }

    Ok(PilotAnalysis {
        items,
        missing_files: inputs.missing_files.clone(),
        watch_phrases: inputs.watch_phrases.clone(),
        stats,
        generated_pairs,
        core_pairs,
    })
}

fn simple_failure(category: &'static str) -> FormatFailure {
    FormatFailure {
        category,
        detail: category.to_owned(),
    }
}

pub(crate) fn format_failures(row: &PilotRow) -> Vec<FormatFailure> {
    if row.malformed {
        return vec![simple_failure("列数")];
    }
    match row.kind {
        PilotKind::Sentence => sentence_failures(&row.text, &row.reading, None),
        PilotKind::Phrase => phrase_row_problems(&row.text, &row.reading).iter().map(phrase_failure).collect(),
        PilotKind::Passage => passage_failures(&row.text, &row.reading),
    }
}

fn sentence_failures(text: &str, reading: &str, sentence_number: Option<usize>) -> Vec<FormatFailure> {
    generated_sentence_text_problems(text)
        .iter()
        .chain(sentence_reading_problems(text, reading).iter())
        .map(|problem| {
            let mut failure = sentence_failure(problem);
            if let Some(number) = sentence_number {
                failure.detail = format!("第{number}文: {}", failure.detail);
            }
            failure
        })
        .collect()
}

fn passage_failures(text: &str, reading: &str) -> Vec<FormatFailure> {
    let mut failures = Vec::new();
    let length = text.chars().count();
    if length > JA_PASSAGE_MAX_CHARS {
        failures.push(FormatFailure {
            category: "段落の字数",
            detail: format!("段落の字数({length})"),
        });
    }
    let text_sentences = text.split_inclusive('。').collect::<Vec<_>>();
    let reading_sentences = reading.split_inclusive('。').collect::<Vec<_>>();
    if !(JA_PASSAGE_MIN_SENTENCES..=JA_PASSAGE_MAX_SENTENCES).contains(&text_sentences.len()) {
        failures.push(FormatFailure {
            category: "段落の文数",
            detail: format!("段落の文数({})", text_sentences.len()),
        });
    }
    if text_sentences.len() == reading_sentences.len() {
        for (index, (sentence, sentence_reading)) in text_sentences.iter().zip(&reading_sentences).enumerate() {
            failures.extend(sentence_failures(sentence, sentence_reading, Some(index + 1)));
        }
    } else {
        failures.push(FormatFailure {
            category: "読みの文数の不一致",
            detail: format!("読みの文数の不一致(本文{}/読み{})", text_sentences.len(), reading_sentences.len()),
        });
        for (index, sentence) in text_sentences.iter().enumerate() {
            failures.extend(
                generated_sentence_text_problems(sentence)
                    .iter()
                    .map(sentence_failure)
                    .map(|failure| FormatFailure {
                        detail: format!("第{}文: {}", index + 1, failure.detail),
                        ..failure
                    }),
            );
        }
        failures.extend(sentence_reading_problems(text, reading).iter().map(sentence_failure));
    }
    failures
}

fn show_chars(characters: &[char]) -> String {
    characters
        .iter()
        .map(|character| {
            if character.is_whitespace() || character.is_control() {
                format!("U+{:04X}", u32::from(*character))
            } else {
                character.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sentence_failure(problem: &SentenceProblem) -> FormatFailure {
    match problem {
        SentenceProblem::Length(length) => FormatFailure {
            category: "字数",
            detail: format!("字数({length})"),
        },
        SentenceProblem::ForbiddenCharacters(characters) => FormatFailure {
            category: "使えない文字",
            detail: format!("使えない文字({})", show_chars(characters)),
        },
        SentenceProblem::MissingFinalPeriod => simple_failure("文末が「。」でない"),
        SentenceProblem::UnbalancedQuotes => simple_failure("鉤括弧の不対応"),
        SentenceProblem::ReadingCharacters(characters) => FormatFailure {
            category: "読みの文字",
            detail: format!("読みの文字({})", show_chars(characters)),
        },
        SentenceProblem::ObsoleteKana => simple_failure("読みにゐ・ゑ"),
        SentenceProblem::LongVowelCount { text, reading } => FormatFailure {
            category: "ーの数の不一致",
            detail: format!("ーの数の不一致(本文{text}/読み{reading})"),
        },
    }
}

fn phrase_failure(problem: &PhraseProblem) -> FormatFailure {
    match problem {
        PhraseProblem::EmptySurface => simple_failure("表記が空"),
        PhraseProblem::EmptyReading => simple_failure("読みが空"),
        PhraseProblem::SurfaceCharacters(characters) => FormatFailure {
            category: "使えない文字",
            detail: format!("使えない文字({})", show_chars(characters)),
        },
        PhraseProblem::ReadingCharacters(characters) => FormatFailure {
            category: "読みの文字",
            detail: format!("読みの文字({})", show_chars(characters)),
        },
        PhraseProblem::ReadingLength(length) => FormatFailure {
            category: "読みの字数",
            detail: format!("読みの字数({length})"),
        },
    }
}

/// Splits a row into units and reads each with the sentence rules. A passage
/// is read one `。`-terminated sentence at a time, as bundled passages are.
fn read_units(row: &PilotRow, segmenter: &Segmenter, fields: IpadicFields) -> Result<Vec<(String, Vec<ReadToken>)>> {
    if row.malformed {
        return Ok(Vec::new());
    }
    let pieces = match row.kind {
        PilotKind::Passage => row.text.split_inclusive('。').map(str::to_owned).collect::<Vec<_>>(),
        PilotKind::Sentence | PilotKind::Phrase => vec![row.text.clone()],
    };
    pieces
        .into_iter()
        .map(|piece| {
            let tokens = ipadic_read_tokens(&piece, segmenter, fields, true)?;
            Ok((piece, tokens))
        })
        .collect()
}

fn compare_reading(row: &PilotRow, tokens: &[ReadToken]) -> (String, ReadingMatch, String) {
    if row.malformed {
        return (String::new(), ReadingMatch::NotChecked, String::new());
    }
    let rendered = tokens
        .iter()
        .map(|token| token.reading.clone().unwrap_or_else(|| format!("[{}:*]", token.surface)))
        .collect::<String>();
    let unreadable = tokens.iter().filter(|token| token.reading.is_none()).collect::<Vec<_>>();
    if !unreadable.is_empty() {
        let words = unreadable.iter().map(|token| token.surface.as_str()).collect::<Vec<_>>().join(", ");
        return (rendered, ReadingMatch::Unreadable, format!("読めない語: {words}"));
    }
    let (matches, llm) = match row.kind {
        PilotKind::Phrase => (phrase_readings_match(&row.reading, &rendered), katakana_to_hiragana(&row.reading)),
        PilotKind::Sentence | PilotKind::Passage => (row.reading == rendered, row.reading.clone()),
    };
    if matches {
        (rendered, ReadingMatch::Match, String::new())
    } else {
        let diff = reading_diff(tokens, &llm);
        (rendered, ReadingMatch::Mismatch, diff)
    }
}

/// Describes where `llm` departs from the IPADIC reading of `tokens`, one
/// entry per run of differing IPADIC tokens:
/// `surface: IPADIC「…」 LLM「…」`, joined with ` / `.
pub(crate) fn reading_diff(tokens: &[ReadToken], llm: &str) -> String {
    let mut ipadic = Vec::new();
    let mut owner = Vec::new();
    let mut token_start = Vec::with_capacity(tokens.len() + 1);
    for (index, token) in tokens.iter().enumerate() {
        token_start.push(ipadic.len());
        for character in token.reading.as_deref().unwrap_or("").chars() {
            ipadic.push(character);
            owner.push(index);
        }
    }
    token_start.push(ipadic.len());
    let llm_chars = llm.chars().collect::<Vec<_>>();
    let (n, m) = (ipadic.len(), llm_chars.len());

    // Longest common subsequence table over suffixes.
    let mut table = vec![vec![0_u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if ipadic[i] == llm_chars[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    // Walk the alignment, recording differing hunks and, for every IPADIC
    // position, the first and last LLM positions aligned with it.
    let mut first_at = vec![usize::MAX; n + 1];
    let mut last_at = vec![0; n + 1];
    let mut hunks = Vec::new();
    let mut hunk: Option<(usize, usize)> = None;
    let (mut i, mut j) = (0, 0);
    loop {
        first_at[i] = first_at[i].min(j);
        last_at[i] = j;
        if i == n && j == m {
            break;
        }
        if i < n && j < m && ipadic[i] == llm_chars[j] && table[i][j] == table[i + 1][j + 1] + 1 {
            if let Some((i0, j0)) = hunk.take() {
                hunks.push((i0, i, j0, j));
            }
            i += 1;
            j += 1;
            continue;
        }
        hunk.get_or_insert((i, j));
        if j < m && (i == n || table[i][j + 1] >= table[i + 1][j]) {
            j += 1;
        } else {
            i += 1;
        }
    }
    if let Some((i0, j0)) = hunk {
        hunks.push((i0, n, j0, m));
    }

    // Widen each hunk to whole tokens and merge overlapping ones.
    let mut spans: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (i0, i1, j0, j1) in hunks {
        let (first, last) = if tokens.is_empty() {
            (0, 0)
        } else if i1 > i0 {
            (owner[i0], owner[i1 - 1])
        } else if i0 > 0 {
            (owner[i0 - 1], owner[i0 - 1])
        } else {
            (0, 0)
        };
        let (a, b) = if tokens.is_empty() {
            (0, 0)
        } else {
            (token_start[first], token_start[last + 1])
        };
        let llm_start = j0.min(last_at[a]);
        let llm_end = j1.max(first_at[b]);
        match spans.last_mut() {
            Some(previous) if previous.1 >= first && !tokens.is_empty() => {
                previous.1 = previous.1.max(last);
                previous.3 = previous.3.max(llm_end);
            }
            _ => spans.push((first, last, llm_start, llm_end)),
        }
    }
    spans
        .into_iter()
        .map(|(first, last, llm_start, llm_end)| {
            let (surface, reading) = if tokens.is_empty() {
                (String::new(), String::new())
            } else {
                let surface = tokens[first..=last].iter().map(|token| token.surface.as_str()).collect::<String>();
                let reading = ipadic[token_start[first]..token_start[last + 1]].iter().collect::<String>();
                (surface, reading)
            };
            let llm_part = llm_chars[llm_start..llm_end.max(llm_start)].iter().collect::<String>();
            format!("{surface}: IPADIC「{reading}」 LLM「{llm_part}」")
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

/// Sorted, deduplicated character 3-grams. A text shorter than three
/// characters yields one padded gram.
pub(crate) fn trigrams(text: &str) -> Vec<[char; 3]> {
    let characters = text.chars().collect::<Vec<_>>();
    let mut grams = match characters.len() {
        0 => Vec::new(),
        1 => vec![[characters[0], '\0', '\0']],
        2 => vec![[characters[0], characters[1], '\0']],
        _ => characters.windows(3).map(|window| [window[0], window[1], window[2]]).collect(),
    };
    grams.sort_unstable();
    grams.dedup();
    grams
}

pub(crate) fn jaccard(left: &[[char; 3]], right: &[[char; 3]]) -> f64 {
    let (mut i, mut j, mut common) = (0, 0, 0_usize);
    while i < left.len() && j < right.len() {
        match left[i].cmp(&right[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = left.len() + right.len() - common;
    if union == 0 { 0.0 } else { common as f64 / union as f64 }
}

type PairCounts = (BTreeMap<(PilotKind, PilotKind), usize>, BTreeMap<PilotKind, usize>);

fn find_near_duplicates(items: &mut [PilotItem], core_sentences: &[CoreRow], core_phrases: &[CoreRow]) -> PairCounts {
    let grams = items.iter().map(|item| trigrams(&item.row.text)).collect::<Vec<_>>();
    let labels = items
        .iter()
        .map(|item| format!("{}:{}:{}", item.row.kind.label(), item.row.setting_id, item.row.text))
        .collect::<Vec<_>>();
    let core = core_sentences
        .iter()
        .map(|row| (format!("core短文:{}", row.text), trigrams(&row.text)))
        .chain(core_phrases.iter().map(|row| (format!("core句:{}", row.text), trigrams(&row.text))))
        .collect::<Vec<_>>();

    let mut generated_pairs = BTreeMap::new();
    let mut core_pairs = BTreeMap::new();
    for left in 0..items.len() {
        if grams[left].is_empty() {
            continue;
        }
        for right in left + 1..items.len() {
            let value = jaccard(&grams[left], &grams[right]);
            if value >= NEAR_DUPLICATE_THRESHOLD {
                let key = sorted_pair(items[left].row.kind, items[right].row.kind);
                *generated_pairs.entry(key).or_insert(0) += 1;
                items[left].near_duplicates.push(NearDuplicate {
                    partner: labels[right].clone(),
                    jaccard: value,
                    core: false,
                });
                items[right].near_duplicates.push(NearDuplicate {
                    partner: labels[left].clone(),
                    jaccard: value,
                    core: false,
                });
            }
        }
        for (label, core_grams) in &core {
            let value = jaccard(&grams[left], core_grams);
            if value >= NEAR_DUPLICATE_THRESHOLD {
                *core_pairs.entry(items[left].row.kind).or_insert(0) += 1;
                items[left].near_duplicates.push(NearDuplicate {
                    partner: label.clone(),
                    jaccard: value,
                    core: true,
                });
            }
        }
    }
    for item in items.iter_mut() {
        item.near_duplicates
            .sort_by(|left, right| right.jaccard.total_cmp(&left.jaccard).then_with(|| left.partner.cmp(&right.partner)));
    }
    (generated_pairs, core_pairs)
}

fn sorted_pair(left: PilotKind, right: PilotKind) -> (PilotKind, PilotKind) {
    if left <= right { (left, right) } else { (right, left) }
}

fn accumulate_units(group: &mut GroupStats, units: &[(String, Vec<ReadToken>)], watch: &[String]) {
    for (text, tokens) in units {
        group.units += 1;
        for phrase in watch {
            if text.contains(phrase.as_str()) {
                *group.watch.entry(phrase.clone()).or_insert(0) += 1;
            }
        }
        if let Some(ending) = sentence_ending(text, tokens) {
            group.units_with_ending += 1;
            *group.endings.entry(ending).or_insert(0) += 1;
        }
        let mut adverbs = BTreeSet::new();
        for token in tokens.iter().filter(|token| token.pos != "記号") {
            group.tokens += 1;
            if token.pos == "副詞" {
                group.adverb_tokens += 1;
                adverbs.insert(token.surface.clone());
            }
        }
        for adverb in adverbs {
            *group.adverbs.entry(adverb).or_insert(0) += 1;
        }
    }
}

/// The surfaces of the last two non-symbol morphemes before the final `。`,
/// joined with ` + `; `None` when the unit does not end with `。`.
pub(crate) fn sentence_ending(text: &str, tokens: &[ReadToken]) -> Option<String> {
    if !text.ends_with('。') {
        return None;
    }
    let period = tokens.iter().rposition(|token| token.surface == "。")?;
    let words = tokens[..period].iter().filter(|token| token.pos != "記号").collect::<Vec<_>>();
    if words.is_empty() {
        return None;
    }
    let start = words.len().saturating_sub(2);
    Some(words[start..].iter().map(|token| token.surface.as_str()).collect::<Vec<_>>().join(" + "))
}

fn is_punctuation(character: char) -> bool {
    matches!(character, '、' | '。' | '「' | '」' | '！' | '？') || character.is_whitespace()
}

fn is_kanji(character: char) -> bool {
    matches!(character, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '々')
}

fn accumulate_chars(group: &mut GroupStats, text: &str, reading: &str) {
    for character in text.chars().filter(|character| !is_punctuation(*character)) {
        group.text_chars += 1;
        if is_kanji(character) {
            group.kanji += 1;
        }
    }
    for character in katakana_to_hiragana(reading).chars().filter(|character| !is_punctuation(*character)) {
        group.reading_chars += 1;
        match character {
            'ゃ' | 'ゅ' | 'ょ' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ゎ' => group.youon += 1,
            'っ' => group.sokuon += 1,
            'ん' => group.hatsuon += 1,
            _ => {}
        }
    }
}

/// `kind<TAB>setting_id<TAB>text<TAB>llm_reading<TAB>ipadic_reading<TAB>format<TAB>reading_match<TAB>reading_diff<TAB>near_duplicates`,
/// with a header line, one row per input row in input order.
pub fn render_report(analysis: &PilotAnalysis) -> String {
    let mut output = String::from("kind\tsetting_id\ttext\tllm_reading\tipadic_reading\tformat\treading_match\treading_diff\tnear_duplicates\n");
    for item in &analysis.items {
        let format = if item.passed() {
            "通過".to_owned()
        } else {
            item.failures.iter().map(|failure| failure.detail.as_str()).collect::<Vec<_>>().join("; ")
        };
        let mut partners = item
            .near_duplicates
            .iter()
            .take(MAX_PARTNERS_SHOWN)
            .map(|duplicate| format!("{} ({:.2})", duplicate.partner, duplicate.jaccard))
            .collect::<Vec<_>>();
        if item.near_duplicates.len() > MAX_PARTNERS_SHOWN {
            partners.push(format!("他{}件", item.near_duplicates.len() - MAX_PARTNERS_SHOWN));
        }
        let fields = [
            item.row.kind.label().to_owned(),
            item.row.setting_id.clone(),
            item.row.text.clone(),
            item.row.reading.clone(),
            item.ipadic_reading.clone(),
            format,
            item.reading_match.label().to_owned(),
            item.reading_diff.clone(),
            partners.join(" | "),
        ];
        output.push_str(&fields.iter().map(|field| field.replace(['\t', '\n'], " ")).collect::<Vec<_>>().join("\t"));
        output.push('\n');
    }
    output
}

/// Per-kind totals used by the summary and the tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KindSummary {
    pub items: usize,
    pub passed: usize,
    /// Among passed items.
    pub matched: usize,
    /// Among passed items.
    pub mismatched: usize,
    /// Among passed items.
    pub unreadable_passed: usize,
    /// Among all items.
    pub unreadable_all: usize,
    /// Items with at least one generated near-duplicate partner.
    pub with_generated_duplicate: usize,
    /// Items with at least one core near-duplicate partner.
    pub with_core_duplicate: usize,
    /// Failure category → items failing for it.
    pub failure_categories: BTreeMap<&'static str, usize>,
}

pub fn kind_summary(analysis: &PilotAnalysis, kind: PilotKind) -> KindSummary {
    let mut summary = KindSummary::default();
    for item in analysis.items.iter().filter(|item| item.row.kind == kind) {
        summary.items += 1;
        if item.reading_match == ReadingMatch::Unreadable {
            summary.unreadable_all += 1;
        }
        if item.passed() {
            summary.passed += 1;
            match item.reading_match {
                ReadingMatch::Match => summary.matched += 1,
                ReadingMatch::Mismatch => summary.mismatched += 1,
                ReadingMatch::Unreadable => summary.unreadable_passed += 1,
                ReadingMatch::NotChecked => {}
            }
        }
        if item.near_duplicates.iter().any(|duplicate| !duplicate.core) {
            summary.with_generated_duplicate += 1;
        }
        if item.near_duplicates.iter().any(|duplicate| duplicate.core) {
            summary.with_core_duplicate += 1;
        }
        for category in item.failures.iter().map(|failure| failure.category).collect::<BTreeSet<_>>() {
            *summary.failure_categories.entry(category).or_insert(0) += 1;
        }
    }
    summary
}

fn percent(numerator: usize, denominator: usize) -> String {
    if denominator == 0 {
        "—".to_owned()
    } else {
        format!("{:.1}%", numerator as f64 * 100.0 / denominator as f64)
    }
}

fn count_rate(numerator: usize, denominator: usize) -> String {
    format!("{numerator}（{}）", percent(numerator, denominator))
}

fn per_hundred(numerator: usize, denominator: usize) -> String {
    if denominator == 0 {
        "—".to_owned()
    } else {
        format!("{:.2}", numerator as f64 * 100.0 / denominator as f64)
    }
}

/// Entries sorted by count descending, then key ascending, at most `limit`.
fn top(map: &BTreeMap<String, usize>, limit: usize) -> Vec<(&str, usize)> {
    let mut entries = map.iter().map(|(key, count)| (key.as_str(), *count)).collect::<Vec<_>>();
    entries.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
    entries.truncate(limit);
    entries
}

fn forbidden_characters(analysis: &PilotAnalysis, kind: PilotKind) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for item in analysis.items.iter().filter(|item| item.row.kind == kind) {
        let mut seen = BTreeSet::new();
        for failure in item.failures.iter().filter(|failure| failure.category == "使えない文字") {
            let inner = failure
                .detail
                .rsplit_once("使えない文字(")
                .and_then(|(_, rest)| rest.strip_suffix(')'))
                .unwrap_or("");
            for character in inner.split(' ').filter(|value| !value.is_empty()) {
                seen.insert(character.to_owned());
            }
        }
        for character in seen {
            *counts.entry(character).or_insert(0) += 1;
        }
    }
    counts
}

/// The Markdown summary: per-kind rates for each check.
pub fn render_summary(analysis: &PilotAnalysis) -> String {
    let mut out = String::new();
    let summaries = PilotKind::ALL
        .iter()
        .map(|kind| (*kind, kind_summary(analysis, *kind)))
        .collect::<BTreeMap<_, _>>();
    let groups = [
        StatGroup::Generated(PilotKind::Sentence),
        StatGroup::Generated(PilotKind::Phrase),
        StatGroup::Generated(PilotKind::Passage),
        StatGroup::CoreSentences,
    ];

    let _ = writeln!(out, "# 生成データの検査結果\n");
    let _ = writeln!(
        out,
        "行ごとの結果は `pilot_report.tsv`．近い重複は文字 3-gram の Jaccard 係数 {NEAR_DUPLICATE_THRESHOLD} 以上．\n"
    );
    for kind in &analysis.missing_files {
        let _ = writeln!(out, "- {} の入力 `{}` が無いため 0 件として扱った．", kind.label(), kind.file_name());
    }
    if !analysis.missing_files.is_empty() {
        out.push('\n');
    }

    let _ = writeln!(out, "## 概要\n");
    let _ = writeln!(
        out,
        "| kind | 件数 | 形式の通過 | 読みの完全一致（通過分のうち） | 不一致（通過分） | IPADIC で読めない（通過分 / 全件） | 生成どうしの近い重複を持つ | core との近い重複を持つ |"
    );
    let _ = writeln!(out, "|---|---:|---:|---:|---:|---:|---:|---:|");
    for (kind, summary) in &summaries {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} / {} | {} | {} |",
            kind.label(),
            summary.items,
            count_rate(summary.passed, summary.items),
            count_rate(summary.matched, summary.passed),
            summary.mismatched,
            summary.unreadable_passed,
            summary.unreadable_all,
            count_rate(summary.with_generated_duplicate, summary.items),
            count_rate(summary.with_core_duplicate, summary.items),
        );
    }

    let _ = writeln!(out, "\n## 1. 形式\n");
    let _ = writeln!(
        out,
        "落ちた理由ごとの件数（1 件が複数の理由で落ちることがある．段落は各文の理由も含む）．\n"
    );
    let categories = summaries
        .values()
        .flat_map(|summary| summary.failure_categories.keys().copied())
        .collect::<BTreeSet<_>>();
    if categories.is_empty() {
        let _ = writeln!(out, "落ちたものは無い．");
    } else {
        let _ = writeln!(out, "| 理由 | 短文 | 句 | 段落 |");
        let _ = writeln!(out, "|---|---:|---:|---:|");
        for category in &categories {
            let cells = PilotKind::ALL
                .iter()
                .map(|kind| summaries[kind].failure_categories.get(category).copied().unwrap_or(0).to_string())
                .collect::<Vec<_>>();
            let _ = writeln!(out, "| {category} | {} |", cells.join(" | "));
        }
        let per_kind = PilotKind::ALL
            .iter()
            .map(|kind| forbidden_characters(analysis, *kind))
            .collect::<Vec<_>>();
        let characters = per_kind.iter().flat_map(|counts| counts.keys().cloned()).collect::<BTreeSet<_>>();
        if !characters.is_empty() {
            let _ = writeln!(out, "\n使えない文字の内訳（その文字を含む件数）．\n");
            let _ = writeln!(out, "| 文字 | 短文 | 句 | 段落 |");
            let _ = writeln!(out, "|---|---:|---:|---:|");
            for character in &characters {
                let cells = per_kind
                    .iter()
                    .map(|counts| counts.get(character).copied().unwrap_or(0).to_string())
                    .collect::<Vec<_>>();
                let _ = writeln!(out, "| {character} | {} |", cells.join(" | "));
            }
        }
    }

    let _ = writeln!(out, "\n## 2. 読みの突き合わせ\n");
    let _ = writeln!(
        out,
        "IPADIC の `reading` 欄（助詞「は」「へ」「を」は表記どおり，カタカナはひらがなへ）で作った読みと，LLM の読みの完全一致．率は形式を通ったもののうち．句は同梱の句と同じく両者のカタカナをひらがなにしてから比べる．\n"
    );
    let _ = writeln!(out, "| kind | 形式の通過 | 一致 | 不一致 | IPADIC で読めない |");
    let _ = writeln!(out, "|---|---:|---:|---:|---:|");
    for (kind, summary) in &summaries {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            kind.label(),
            summary.passed,
            count_rate(summary.matched, summary.passed),
            count_rate(summary.mismatched, summary.passed),
            count_rate(summary.unreadable_passed, summary.passed),
        );
    }

    let _ = writeln!(out, "\n## 3. 近い重複\n");
    let _ = writeln!(
        out,
        "| kind | 件数 | 生成どうしの近い重複を持つ | core との近い重複を持つ | core との組の数 |"
    );
    let _ = writeln!(out, "|---|---:|---:|---:|---:|");
    for (kind, summary) in &summaries {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            kind.label(),
            summary.items,
            count_rate(summary.with_generated_duplicate, summary.items),
            count_rate(summary.with_core_duplicate, summary.items),
            analysis.core_pairs.get(kind).copied().unwrap_or(0),
        );
    }
    let _ = writeln!(out, "\n生成どうしの組の数（kind の組み合わせごと）．\n");
    let _ = writeln!(out, "| 組み合わせ | 組の数 |");
    let _ = writeln!(out, "|---|---:|");
    for (index, left) in PilotKind::ALL.iter().enumerate() {
        for right in &PilotKind::ALL[index..] {
            let count = analysis.generated_pairs.get(&(*left, *right)).copied().unwrap_or(0);
            let _ = writeln!(out, "| {} × {} | {count} |", left.label(), right.label());
        }
    }

    let _ = writeln!(out, "\n## 4. 言い回しの偏り\n");
    let _ = writeln!(
        out,
        "単位は文（短文 1 件，段落は `。` で分けた各文，句は 1 件）．形式で落ちたものも含む．core 短文は参考．\n"
    );
    let header = groups.iter().map(|group| group.label()).collect::<Vec<_>>().join(" | ");
    let align = groups.iter().map(|_| "---:").collect::<Vec<_>>().join("|");
    let stats = |group: &StatGroup| analysis.stats.get(group).cloned().unwrap_or_default();
    let _ = writeln!(out, "| | {header} |");
    let _ = writeln!(out, "|---|{align}|");
    let _ = writeln!(
        out,
        "| 文の数 | {} |",
        groups.iter().map(|group| stats(group).units.to_string()).collect::<Vec<_>>().join(" | ")
    );

    let _ = writeln!(out, "\n### (a) 注意する表現を含む文の率\n");
    let _ = writeln!(out, "| 表現 | {header} |");
    let _ = writeln!(out, "|---|{align}|");
    for phrase in &analysis.watch_phrases {
        let cells = groups
            .iter()
            .map(|group| {
                let group = stats(group);
                count_rate(group.watch.get(phrase).copied().unwrap_or(0), group.units)
            })
            .collect::<Vec<_>>();
        let _ = writeln!(out, "| {phrase} | {} |", cells.join(" | "));
    }

    let _ = writeln!(
        out,
        "\n### (b) 文末表現の上位 {TOP_N}\n\n`。` の直前の IPADIC の最後の 2 形態素（記号を除く）．率は文末が `。` の文のうち．句は `。` で終わらないので対象外．\n"
    );
    for group in groups.iter().filter(|group| **group != StatGroup::Generated(PilotKind::Phrase)) {
        let group_stats = stats(group);
        let _ = writeln!(out, "**{}**（{} 文）\n", group.label(), group_stats.units_with_ending);
        write_top_table(&mut out, "文末表現", &top(&group_stats.endings, TOP_N), group_stats.units_with_ending);
    }

    let _ = writeln!(
        out,
        "\n### (c) 副詞の上位 {TOP_N}\n\nIPADIC の品詞が副詞の語（表層形）．率はその語を含む文の率．\n"
    );
    let _ = writeln!(out, "| | {header} |");
    let _ = writeln!(out, "|---|{align}|");
    let _ = writeln!(
        out,
        "| 副詞 / 形態素 100 あたり | {} |",
        groups
            .iter()
            .map(|group| {
                let group = stats(group);
                per_hundred(group.adverb_tokens, group.tokens)
            })
            .collect::<Vec<_>>()
            .join(" | ")
    );
    out.push('\n');
    for group in &groups {
        let group_stats = stats(group);
        let _ = writeln!(out, "**{}**（{} 文）\n", group.label(), group_stats.units);
        write_top_table(&mut out, "副詞", &top(&group_stats.adverbs, TOP_N), group_stats.units);
    }

    let _ = writeln!(out, "\n## 5. 文字と音\n");
    let _ = writeln!(
        out,
        "漢字の比率は本文の文字（`、。「」！？` を除く）に占める漢字（`々` を含む）の割合．拗音・促音・撥音は読み（同じ記号を除く）100 字あたりの数で，拗音は小さい `ゃゅょぁぃぅぇぉゎ` を 1 つと数える．生成データは LLM の読みを使う．形式で落ちたものも含む．\n"
    );
    let _ = writeln!(
        out,
        "| | 本文の字数 | 漢字の比率 | 読みの字数 | 拗音 / 100 字 | 促音 / 100 字 | 撥音 / 100 字 |"
    );
    let _ = writeln!(out, "|---|---:|---:|---:|---:|---:|---:|");
    for group in groups.iter().chain([StatGroup::CorePhrases].iter()) {
        let group_stats = stats(group);
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} |",
            group.label(),
            group_stats.text_chars,
            percent(group_stats.kanji, group_stats.text_chars),
            group_stats.reading_chars,
            per_hundred(group_stats.youon, group_stats.reading_chars),
            per_hundred(group_stats.sokuon, group_stats.reading_chars),
            per_hundred(group_stats.hatsuon, group_stats.reading_chars),
        );
    }
    out
}

fn write_top_table(out: &mut String, label: &str, entries: &[(&str, usize)], denominator: usize) {
    if entries.is_empty() {
        let _ = writeln!(out, "該当なし．\n");
        return;
    }
    let _ = writeln!(out, "| 順位 | {label} | 文の数 | 率 |");
    let _ = writeln!(out, "|---:|---|---:|---:|");
    for (rank, (key, count)) in entries.iter().enumerate() {
        let _ = writeln!(out, "| {} | {key} | {count} | {} |", rank + 1, percent(*count, denominator));
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(surface: &str, reading: &str) -> ReadToken {
        ReadToken {
            surface: surface.to_owned(),
            pos: "名詞".to_owned(),
            reading: Some(reading.to_owned()),
        }
    }

    #[test]
    fn reading_diff_names_the_differing_token() {
        let tokens = [token("春風", "しゅんぷう"), token("が", "が"), token("吹く", "ふく"), token("。", "。")];
        assert_eq!(reading_diff(&tokens, "はるかぜがふく。"), "春風: IPADIC「しゅんぷう」 LLM「はるかぜ」");
    }

    #[test]
    fn reading_diff_handles_insertions_and_deletions_at_token_edges() {
        let tokens = [token("私", "わたし"), token("は", "は"), token("行く", "いく")];
        assert_eq!(reading_diff(&tokens, "わたくしはいく"), "私: IPADIC「わたし」 LLM「わたくし」");
        assert_eq!(reading_diff(&tokens, "わたしわいく"), "は: IPADIC「は」 LLM「わ」");
        assert_eq!(reading_diff(&tokens, "わたしはいくよ"), "行く: IPADIC「いく」 LLM「いくよ」");
    }

    #[test]
    fn trigram_jaccard_is_symmetric_and_bounded() {
        let left = trigrams("今日は雨が降る。");
        let right = trigrams("今日は雨が降った。");
        assert!((jaccard(&left, &right) - jaccard(&right, &left)).abs() < f64::EPSILON);
        assert!((jaccard(&left, &left) - 1.0).abs() < f64::EPSILON);
        assert_eq!(jaccard(&left, &trigrams("まったく別の話題です。")), 0.0);
    }
}
