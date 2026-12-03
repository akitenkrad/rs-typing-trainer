//! Bundled and user-provided prompt data.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use flate2::read::GzDecoder;

use crate::config::DataConfig;
use crate::error::{AppError, AppResult};
use crate::i18n::Lang;

const WORDS_EN_GZ: &[u8] = include_bytes!("../../data/en_words.tsv.gz");
const WORDS_JA_GZ: &[u8] = include_bytes!("../../data/ja_words.tsv.gz");
const PHRASES_EN_GZ: &[u8] = include_bytes!("../../data/en_phrases.tsv.gz");
const PHRASES_JA_GZ: &[u8] = include_bytes!("../../data/ja_phrases.tsv.gz");
const SENTENCES_EN_GZ: &[u8] = include_bytes!("../../data/en_sentences.tsv.gz");
const SENTENCES_JA_GZ: &[u8] = include_bytes!("../../data/ja_sentences.tsv.gz");
const GEN_SENTENCES_JA_GZ: &[u8] = include_bytes!("../../data/ja_gen_sentences.tsv.gz");
const GEN_PHRASES_JA_GZ: &[u8] = include_bytes!("../../data/ja_gen_phrases.tsv.gz");
const GEN_PASSAGES_JA_GZ: &[u8] = include_bytes!("../../data/ja_gen_passages.tsv.gz");
const GEN_SETTINGS_GZ: &[u8] = include_bytes!("../../data/gen_settings.tsv.gz");
/// Aozora Bunko works cited by the bundled Japanese sentences:
/// `id<TAB>author<TAB>title`.
const AOZORA_WORKS_GZ: &[u8] = include_bytes!("../../data/aozora_works.tsv.gz");
/// Japanese passages (MYTASK-3639): consecutive sentences of one Aozora
/// Bunko work, `text<TAB>reading<TAB>work id<TAB>author<TAB>tier`.
const PASSAGES_JA_GZ: &[u8] = include_bytes!("../../data/ja_passages.tsv.gz");

static BUNDLED: OnceLock<Result<BundledText, String>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataKind {
    EnglishWord,
    JapaneseWord,
    EnglishPhrase,
    JapanesePhrase,
    EnglishSentence,
    JapaneseSentence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Core,
    Ext,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataItem {
    pub kind: DataKind,
    pub key: String,
    pub text: String,
    pub reading: Option<String>,
    pub rank: Option<usize>,
    pub tier: Tier,
    pub source_id: Option<String>,
    pub author: Option<String>,
}

#[derive(Clone, Debug)]
struct BundledText {
    words_en: String,
    words_ja: String,
    phrases_en: String,
    phrases_ja: String,
    gen_phrases_ja: String,
    sentences_en: String,
    sentences_ja: String,
    gen_sentences_ja: String,
    passages_ja: String,
    gen_passages_ja: String,
    gen_settings: String,
    aozora_works: String,
}

/// Where a bundled sentence comes from, shown under the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptSource {
    /// A public-domain work published by Aozora Bunko.
    Aozora { work_id: String, author: String, title: String },
    /// A sentence of the Tatoeba CC0 export, by its sentence number.
    Tatoeba { sentence_id: String },
    /// Several Tatoeba sentences typed as one passage, in order.
    TatoebaSet { sentence_ids: Vec<String> },
    /// Text authored for this project with an LLM under one generated setting.
    Generated { setting_id: String, genre: String, genre_en: String },
}

impl PromptSource {
    /// The one-line credit in the display language.
    pub fn label(&self, lang: Lang) -> String {
        match (self, lang) {
            (Self::Aozora { author, title, .. }, Lang::Ja) => format!("{author}『{title}』（青空文庫）"),
            (Self::Aozora { author, title, .. }, Lang::En) => format!("{author}, \"{title}\" (Aozora Bunko)"),
            (Self::Tatoeba { sentence_id }, _) => format!("Tatoeba #{sentence_id}"),
            (Self::TatoebaSet { sentence_ids }, _) => {
                format!("Tatoeba {}", sentence_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(" "))
            }
            (Self::Generated { genre, .. }, Lang::Ja) => format!("生成文（{genre}）"),
            (Self::Generated { genre_en, .. }, Lang::En) => format!("Generated text ({genre_en})"),
        }
    }
}

/// A passage of consecutive sentences of one work, typed as one prompt
/// (MYTASK-3638/3639).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JapanesePassage {
    pub text: String,
    pub reading: String,
    pub source: Option<PromptSource>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JapaneseText {
    pub text: String,
    pub reading: String,
}

pub trait TrainingDataSource {
    fn words_en(&self) -> &[String];
    fn words_ja(&self) -> &[JapaneseText];
    fn phrases_en(&self) -> &[String];
    fn phrases_ja(&self) -> &[JapaneseText];
    fn sentences_en(&self) -> &[String];
    fn sentences_ja(&self) -> &[JapaneseText];
}

#[derive(Clone, Debug)]
pub struct DataCatalog {
    words_en: Vec<String>,
    words_ja: Vec<JapaneseText>,
    phrases_en: Vec<String>,
    phrases_ja: Vec<JapaneseText>,
    sentences_en: Vec<String>,
    sentences_ja: Vec<JapaneseText>,
    passages_ja: Vec<JapanesePassage>,
    fixed: Vec<DataItem>,
    /// Sources of the bundled sentences, by `DataItem::key`. Sentences read
    /// from the user's own files have none.
    sources: HashMap<String, PromptSource>,
}

impl DataCatalog {
    pub fn load(config: &DataConfig, home: &Path) -> AppResult<Self> {
        let bundled = bundled_text()?;
        let generated_settings = parse_generated_settings(&bundled.gen_settings)?;
        let words_en_source = read_or_bundled(config.words_en.as_deref(), &bundled.words_en, home)?;
        let words_ja_source = read_or_bundled(config.words_ja.as_deref(), &bundled.words_ja, home)?;
        let phrases_en_user = config
            .phrases_en
            .as_deref()
            .map(|path| std::fs::read_to_string(expand_tilde(path, home)))
            .transpose()?;
        let phrases_ja_user = config
            .phrases_ja
            .as_deref()
            .map(|path| std::fs::read_to_string(expand_tilde(path, home)))
            .transpose()?;
        let sentences_en_source = read_or_bundled(config.sentences_en.as_deref(), &bundled.sentences_en, home)?;
        let sentences_ja_source = read_or_bundled(config.sentences_ja.as_deref(), &bundled.sentences_ja, home)?;
        let mut fixed = Vec::new();
        fixed.extend(parse_english_items(&words_en_source, DataKind::EnglishWord, config.words_en.is_none())?);
        fixed.extend(parse_japanese_items(&words_ja_source, DataKind::JapaneseWord, config.words_ja.is_none())?);
        let mut english_phrase_items = parse_english_items(&bundled.phrases_en, DataKind::EnglishPhrase, true)?;
        if let Some(source) = &phrases_en_user {
            english_phrase_items.extend(parse_english_items(source, DataKind::EnglishPhrase, false)?);
        }
        let mut seen_phrase_keys = HashSet::new();
        english_phrase_items.retain(|item| seen_phrase_keys.insert(item.key.clone()));
        fixed.extend(english_phrase_items);
        let mut japanese_phrase_items = parse_japanese_items(&bundled.phrases_ja, DataKind::JapanesePhrase, true)?;
        let next_phrase_rank = japanese_phrase_items.iter().filter_map(|item| item.rank).max().unwrap_or(0) + 1;
        japanese_phrase_items.extend(parse_generated_items(
            &bundled.gen_phrases_ja,
            DataKind::JapanesePhrase,
            Some(next_phrase_rank),
        )?);
        if let Some(source) = &phrases_ja_user {
            japanese_phrase_items.extend(parse_japanese_items(source, DataKind::JapanesePhrase, false)?);
        }
        seen_phrase_keys.clear();
        japanese_phrase_items.retain(|item| seen_phrase_keys.insert(item.key.clone()));
        fixed.extend(japanese_phrase_items);
        fixed.extend(parse_english_items(
            &sentences_en_source,
            DataKind::EnglishSentence,
            config.sentences_en.is_none(),
        )?);
        fixed.extend(parse_japanese_items(
            &sentences_ja_source,
            DataKind::JapaneseSentence,
            config.sentences_ja.is_none(),
        )?);
        if config.sentences_ja.is_none() {
            fixed.extend(parse_generated_items(&bundled.gen_sentences_ja, DataKind::JapaneseSentence, None)?);
        }
        let mut phrases_en = load_one_column_source(&bundled.phrases_en, true)?;
        if let Some(source) = &phrases_en_user {
            phrases_en.extend(load_one_column_source(source, false)?);
        }
        let mut seen_english_phrases = HashSet::new();
        phrases_en.retain(|text| seen_english_phrases.insert(text.clone()));
        let mut phrases_ja = load_japanese_source(&bundled.phrases_ja)?;
        phrases_ja.extend(load_japanese_source(&bundled.gen_phrases_ja)?);
        if let Some(source) = &phrases_ja_user {
            phrases_ja.extend(load_japanese_source(source)?);
        }
        let mut seen_japanese_phrases = HashSet::new();
        phrases_ja.retain(|row| seen_japanese_phrases.insert((row.text.clone(), row.reading.clone())));
        let mut sources = sentence_sources(&fixed, &bundled.aozora_works)?;
        if config.sentences_ja.is_none() {
            sources.extend(generated_sentence_sources(&bundled.gen_sentences_ja, &generated_settings)?);
        }
        let mut sentences_ja = load_japanese_source(&sentences_ja_source)?;
        if config.sentences_ja.is_none() {
            sentences_ja.extend(load_japanese_source(&bundled.gen_sentences_ja)?);
        }
        let mut passages_ja = parse_japanese_passages(&bundled.passages_ja, &bundled.aozora_works)?;
        passages_ja.extend(parse_generated_passages(&bundled.gen_passages_ja, &generated_settings)?);
        Ok(Self {
            words_en: load_one_column_source(&words_en_source, config.words_en.is_none())?,
            words_ja: load_japanese_source(&words_ja_source)?,
            phrases_en,
            phrases_ja,
            sentences_en: load_one_column_source(&sentences_en_source, config.sentences_en.is_none())?,
            sentences_ja,
            passages_ja,
            fixed,
            sources,
        })
    }

    /// The source of a bundled sentence (`EnglishSentence` or
    /// `JapaneseSentence`), if it has one.
    pub fn sentence_source(&self, kind: DataKind, text: &str, reading: Option<&str>) -> Option<&PromptSource> {
        let key = match kind {
            DataKind::EnglishSentence => format!("{}:{text}", kind_key(kind)),
            DataKind::JapaneseSentence => format!("{}:{text}\t{}", kind_key(kind), reading?),
            _ => return None,
        };
        self.sources.get(&key)
    }

    /// Bundled Japanese passages (consecutive sentences of one work). Empty
    /// when the build carries none.
    pub fn passages_ja(&self) -> &[JapanesePassage] {
        &self.passages_ja
    }

    /// Immutable complete data used by benchmarks and daily-deck construction.
    pub fn fixed_items(&self, kind: DataKind) -> Vec<&DataItem> {
        self.fixed.iter().filter(|item| item.kind == kind).collect()
    }

    pub fn all_fixed_items(&self) -> &[DataItem] {
        &self.fixed
    }

    /// Keep only the selected daily-deck keys in one category while leaving
    /// the other fixed categories intact.
    pub fn retain_kind_keys(&mut self, kind: DataKind, keys: &HashSet<String>) {
        self.fixed.retain(|item| item.kind != kind || keys.contains(&item.key));
        match kind {
            DataKind::EnglishWord => self.words_en.retain(|text| keys.contains(&format!("en-word:{text}"))),
            DataKind::EnglishPhrase => self.phrases_en.retain(|text| keys.contains(&format!("en-phrase:{text}"))),
            DataKind::EnglishSentence => self.sentences_en.retain(|text| keys.contains(&format!("en-sentence:{text}"))),
            DataKind::JapaneseWord => self
                .words_ja
                .retain(|row| keys.contains(&format!("ja-word:{}\t{}", row.text, row.reading))),
            DataKind::JapanesePhrase => self
                .phrases_ja
                .retain(|row| keys.contains(&format!("ja-phrase:{}\t{}", row.text, row.reading))),
            DataKind::JapaneseSentence => self
                .sentences_ja
                .retain(|row| keys.contains(&format!("ja-sentence:{}\t{}", row.text, row.reading))),
        }
    }

    pub fn exclude_readings(&mut self, excluded: &HashSet<(String, String)>) {
        self.passages_ja
            .retain(|row| !excluded.contains(&(row.text.clone(), row.reading.clone())));
        self.words_ja.retain(|row| !excluded.contains(&(row.text.clone(), row.reading.clone())));
        self.phrases_ja.retain(|row| !excluded.contains(&(row.text.clone(), row.reading.clone())));
        self.sentences_ja
            .retain(|row| !excluded.contains(&(row.text.clone(), row.reading.clone())));
        self.fixed.retain(|item| {
            item.reading
                .as_ref()
                .is_none_or(|reading| !excluded.contains(&(item.text.clone(), reading.clone())))
        });
    }

    /// Replace locally corrected Japanese readings before exclusions and
    /// daily-deck selection are applied. Each row is looked up exactly once,
    /// so a correction whose old reading is another correction's new reading
    /// does not create a replacement chain.
    pub fn apply_reading_corrections(
        &mut self,
        word_corrections: &HashMap<(String, String), String>,
        sentence_corrections: &HashMap<(String, String), String>,
    ) {
        apply_corrections_to_texts(&mut self.words_ja, word_corrections);
        apply_corrections_to_texts(&mut self.phrases_ja, word_corrections);
        apply_corrections_to_texts(&mut self.sentences_ja, sentence_corrections);
        for passage in &mut self.passages_ja {
            if let Some(correct) = sentence_corrections.get(&(passage.text.clone(), passage.reading.clone())) {
                passage.reading.clone_from(correct);
            }
        }

        let mut source_rekeys = Vec::new();
        for item in &mut self.fixed {
            let corrections = match item.kind {
                DataKind::JapaneseWord | DataKind::JapanesePhrase => word_corrections,
                DataKind::JapaneseSentence => sentence_corrections,
                _ => continue,
            };
            let Some(wrong_reading) = item.reading.as_ref() else {
                continue;
            };
            let Some(correct_reading) = corrections.get(&(item.text.clone(), wrong_reading.clone())) else {
                continue;
            };
            let old_key = item.key.clone();
            item.reading = Some(correct_reading.clone());
            item.key = format!("{}:{}\t{}", kind_key(item.kind), item.text, correct_reading);
            if item.kind == DataKind::JapaneseSentence {
                source_rekeys.push((old_key, item.key.clone()));
            }
        }
        for (old_key, new_key) in source_rekeys {
            if let Some(source) = self.sources.remove(&old_key) {
                self.sources.insert(new_key, source);
            }
        }
    }
}

fn apply_corrections_to_texts(rows: &mut [JapaneseText], corrections: &HashMap<(String, String), String>) {
    for row in rows {
        if let Some(correct) = corrections.get(&(row.text.clone(), row.reading.clone())) {
            row.reading.clone_from(correct);
        }
    }
}

impl TrainingDataSource for DataCatalog {
    fn words_en(&self) -> &[String] {
        &self.words_en
    }

    fn words_ja(&self) -> &[JapaneseText] {
        &self.words_ja
    }

    fn phrases_en(&self) -> &[String] {
        &self.phrases_en
    }

    fn phrases_ja(&self) -> &[JapaneseText] {
        &self.phrases_ja
    }

    fn sentences_en(&self) -> &[String] {
        &self.sentences_en
    }

    fn sentences_ja(&self) -> &[JapaneseText] {
        &self.sentences_ja
    }
}

fn load_one_column_source(source: &str, bundled_source: bool) -> AppResult<Vec<String>> {
    let rows = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            if bundled_source {
                line.split('\t').next().unwrap_or(line).to_owned()
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Err(AppError::Record("prompt data contains no usable rows".to_owned()));
    }
    Ok(rows)
}

fn load_japanese_source(source: &str) -> AppResult<Vec<JapaneseText>> {
    let mut rows = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        let Some(text) = fields.next() else {
            continue;
        };
        let Some(reading) = fields.next() else {
            return Err(AppError::Record(format!("Japanese TSV line {} must contain text and reading", index + 1)));
        };
        if text.is_empty() || reading.is_empty() {
            return Err(AppError::Record(format!("Japanese TSV line {} has an empty field", index + 1)));
        }
        rows.push(JapaneseText {
            text: text.to_owned(),
            reading: reading.to_owned(),
        });
    }
    if rows.is_empty() {
        return Err(AppError::Record("prompt data contains no usable rows".to_owned()));
    }
    Ok(rows)
}

fn parse_english_items(source: &str, kind: DataKind, bundled: bool) -> AppResult<Vec<DataItem>> {
    let mut items = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        let text = fields[0];
        let (rank, tier) = if bundled {
            let tier_index = match kind {
                DataKind::EnglishWord => 2,
                DataKind::EnglishPhrase => 2,
                DataKind::EnglishSentence => 2,
                _ => unreachable!(),
            };
            if fields.len() <= tier_index {
                return Err(AppError::Record(format!("bundled TSV line {} has too few fields", index + 1)));
            }
            let rank = (kind == DataKind::EnglishWord)
                .then(|| fields[1].parse::<usize>())
                .transpose()
                .map_err(|_| AppError::Record(format!("bundled TSV line {} has an invalid rank", index + 1)))?;
            (rank, parse_tier(fields[tier_index], index + 1)?)
        } else {
            (None, Tier::Ext)
        };
        // Bundled English sentences carry their Tatoeba sentence number.
        let source_id = (bundled && kind == DataKind::EnglishSentence).then(|| fields[1].to_owned());
        items.push(DataItem {
            kind,
            key: format!("{}:{text}", kind_key(kind)),
            text: text.to_owned(),
            reading: None,
            rank,
            tier,
            source_id,
            author: None,
        });
    }
    Ok(items)
}

fn parse_japanese_items(source: &str, kind: DataKind, bundled: bool) -> AppResult<Vec<DataItem>> {
    let mut items = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() < 2 {
            return Err(AppError::Record(format!("Japanese TSV line {} must contain text and reading", index + 1)));
        }
        let (rank, source_id, author, tier) = if bundled {
            match kind {
                DataKind::JapaneseWord => {
                    if fields.len() != 4 {
                        return Err(AppError::Record(format!("bundled Japanese word line {} needs four fields", index + 1)));
                    }
                    let rank = fields[2]
                        .parse::<usize>()
                        .map_err(|_| AppError::Record(format!("bundled Japanese word line {} has an invalid rank", index + 1)))?;
                    (Some(rank), None, None, parse_tier(fields[3], index + 1)?)
                }
                DataKind::JapanesePhrase => {
                    if fields.len() != 4 {
                        return Err(AppError::Record(format!("bundled Japanese phrase line {} needs four fields", index + 1)));
                    }
                    let rank = fields[2]
                        .parse::<usize>()
                        .map_err(|_| AppError::Record(format!("bundled Japanese phrase line {} has an invalid rank", index + 1)))?;
                    (Some(rank), None, None, parse_tier(fields[3], index + 1)?)
                }
                DataKind::JapaneseSentence => {
                    if fields.len() != 5 {
                        return Err(AppError::Record(format!(
                            "bundled Japanese sentence line {} needs five fields",
                            index + 1
                        )));
                    }
                    (
                        None,
                        Some(fields[2].to_owned()),
                        Some(fields[3].to_owned()),
                        parse_tier(fields[4], index + 1)?,
                    )
                }
                _ => unreachable!(),
            }
        } else {
            (None, None, None, Tier::Ext)
        };
        items.push(DataItem {
            kind,
            key: format!("{}:{}\t{}", kind_key(kind), fields[0], fields[1]),
            text: fields[0].to_owned(),
            reading: Some(fields[1].to_owned()),
            rank,
            tier,
            source_id,
            author,
        });
    }
    Ok(items)
}

fn parse_generated_items(source: &str, kind: DataKind, first_rank: Option<usize>) -> AppResult<Vec<DataItem>> {
    let mut items = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 4 || fields[0].is_empty() || fields[1].is_empty() || fields[2].is_empty() {
            return Err(AppError::Record(format!(
                "generated Japanese TSV line {} needs four non-empty fields",
                index + 1
            )));
        }
        let rank = first_rank.map(|rank| rank + items.len());
        let source_id = (kind == DataKind::JapaneseSentence).then(|| fields[2].to_owned());
        items.push(DataItem {
            kind,
            key: format!("{}:{}\t{}", kind_key(kind), fields[0], fields[1]),
            text: fields[0].to_owned(),
            reading: Some(fields[1].to_owned()),
            rank,
            tier: parse_tier(fields[3], index + 1)?,
            source_id,
            author: None,
        });
    }
    Ok(items)
}

#[derive(Clone, Debug)]
struct GeneratedSetting {
    genre: String,
    genre_en: String,
}

fn parse_generated_settings(source: &str) -> AppResult<HashMap<String, GeneratedSetting>> {
    let mut settings = HashMap::new();
    for (index, line) in source.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 7 || fields[0].is_empty() || fields[1].is_empty() || fields[2].is_empty() {
            return Err(AppError::Record(format!("generated setting line {} needs seven fields", index + 1)));
        }
        if settings
            .insert(
                fields[0].to_owned(),
                GeneratedSetting {
                    genre: fields[1].to_owned(),
                    genre_en: fields[2].to_owned(),
                },
            )
            .is_some()
        {
            return Err(AppError::Record(format!("generated setting line {} duplicates {}", index + 1, fields[0])));
        }
    }
    Ok(settings)
}

fn generated_source(setting_id: &str, settings: &HashMap<String, GeneratedSetting>, line: usize) -> AppResult<PromptSource> {
    let setting = settings
        .get(setting_id)
        .ok_or_else(|| AppError::Record(format!("generated Japanese TSV line {line} references unknown setting {setting_id}")))?;
    Ok(PromptSource::Generated {
        setting_id: setting_id.to_owned(),
        genre: setting.genre.clone(),
        genre_en: setting.genre_en.clone(),
    })
}

fn generated_sentence_sources(source: &str, settings: &HashMap<String, GeneratedSetting>) -> AppResult<HashMap<String, PromptSource>> {
    let mut sources = HashMap::new();
    for (index, line) in source.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 4 {
            return Err(AppError::Record(format!("generated Japanese TSV line {} needs four fields", index + 1)));
        }
        let key = format!("{}:{}\t{}", kind_key(DataKind::JapaneseSentence), fields[0], fields[1]);
        sources.insert(key, generated_source(fields[2], settings, index + 1)?);
    }
    Ok(sources)
}

fn parse_generated_passages(source: &str, settings: &HashMap<String, GeneratedSetting>) -> AppResult<Vec<JapanesePassage>> {
    let mut passages = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 4 || fields[0].is_empty() || fields[1].is_empty() || fields[2].is_empty() {
            return Err(AppError::Record(format!(
                "generated passage line {} needs four non-empty fields",
                index + 1
            )));
        }
        parse_tier(fields[3], index + 1)?;
        passages.push(JapanesePassage {
            text: fields[0].to_owned(),
            reading: fields[1].to_owned(),
            source: Some(generated_source(fields[2], settings, index + 1)?),
        });
    }
    Ok(passages)
}

/// The Aozora Bunko work table: `id → (author, title)`.
fn aozora_work_table(aozora_works: &str) -> AppResult<HashMap<&str, (&str, &str)>> {
    let mut works = HashMap::new();
    for (index, line) in aozora_works.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 3 {
            return Err(AppError::Record(format!("bundled Aozora work line {} needs three fields", index + 1)));
        }
        works.insert(fields[0], (fields[1], fields[2]));
    }
    Ok(works)
}

/// Japanese passages, `text<TAB>reading<TAB>work id<TAB>author<TAB>tier`;
/// the title comes from the work table.
pub fn parse_japanese_passages(source: &str, aozora_works: &str) -> AppResult<Vec<JapanesePassage>> {
    let works = aozora_work_table(aozora_works)?;
    let mut passages = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() < 2 || fields[0].is_empty() || fields[1].is_empty() {
            return Err(AppError::Record(format!("bundled passage line {} needs text and reading", index + 1)));
        }
        let source = fields.get(2).filter(|id| !id.is_empty()).map(|id| {
            let (author, title) = works.get(id).copied().unwrap_or((fields.get(3).copied().unwrap_or_default(), ""));
            PromptSource::Aozora {
                work_id: (*id).to_owned(),
                author: author.to_owned(),
                title: title.to_owned(),
            }
        });
        passages.push(JapanesePassage {
            text: fields[0].to_owned(),
            reading: fields[1].to_owned(),
            source,
        });
    }
    Ok(passages)
}

/// Whether the build carries Japanese passages.
pub fn has_bundled_japanese_passages() -> bool {
    bundled_text().is_ok_and(|bundled| bundled.passages_ja.lines().any(|line| !line.trim().is_empty() && !line.starts_with('#')))
}

/// Sources of the bundled sentences: Tatoeba numbers for English, and the
/// Aozora Bunko work (looked up in the bundled work table) for Japanese.
fn sentence_sources(items: &[DataItem], aozora_works: &str) -> AppResult<HashMap<String, PromptSource>> {
    let works = aozora_work_table(aozora_works)?;
    let mut sources = HashMap::new();
    for item in items {
        let Some(id) = item.source_id.as_deref() else {
            continue;
        };
        let source = match item.kind {
            DataKind::EnglishSentence => PromptSource::Tatoeba { sentence_id: id.to_owned() },
            DataKind::JapaneseSentence => {
                let Some((author, title)) = works.get(id) else {
                    continue;
                };
                PromptSource::Aozora {
                    work_id: id.to_owned(),
                    author: (*author).to_owned(),
                    title: (*title).to_owned(),
                }
            }
            _ => continue,
        };
        sources.insert(item.key.clone(), source);
    }
    Ok(sources)
}

fn parse_tier(value: &str, line: usize) -> AppResult<Tier> {
    match value {
        "core" => Ok(Tier::Core),
        "ext" => Ok(Tier::Ext),
        _ => Err(AppError::Record(format!("bundled TSV line {line} has invalid tier {value}"))),
    }
}

fn kind_key(kind: DataKind) -> &'static str {
    match kind {
        DataKind::EnglishWord => "en-word",
        DataKind::JapaneseWord => "ja-word",
        DataKind::EnglishPhrase => "en-phrase",
        DataKind::JapanesePhrase => "ja-phrase",
        DataKind::EnglishSentence => "en-sentence",
        DataKind::JapaneseSentence => "ja-sentence",
    }
}

fn bundled_text() -> AppResult<&'static BundledText> {
    BUNDLED
        .get_or_init(|| {
            Ok(BundledText {
                words_en: decompress(WORDS_EN_GZ)?,
                words_ja: decompress(WORDS_JA_GZ)?,
                phrases_en: decompress(PHRASES_EN_GZ)?,
                phrases_ja: decompress(PHRASES_JA_GZ)?,
                gen_phrases_ja: decompress(GEN_PHRASES_JA_GZ)?,
                sentences_en: decompress(SENTENCES_EN_GZ)?,
                sentences_ja: decompress(SENTENCES_JA_GZ)?,
                gen_sentences_ja: decompress(GEN_SENTENCES_JA_GZ)?,
                passages_ja: decompress(PASSAGES_JA_GZ)?,
                gen_passages_ja: decompress(GEN_PASSAGES_JA_GZ)?,
                gen_settings: decompress(GEN_SETTINGS_GZ)?,
                aozora_works: decompress(AOZORA_WORKS_GZ)?,
            })
        })
        .as_ref()
        .map_err(|error| AppError::Record(error.clone()))
}

fn decompress(bytes: &[u8]) -> Result<String, String> {
    let mut text = String::new();
    GzDecoder::new(bytes)
        .read_to_string(&mut text)
        .map_err(|error| format!("failed to decompress bundled prompt data: {error}"))?;
    Ok(text)
}

fn read_or_bundled(path: Option<&Path>, bundled: &str, home: &Path) -> AppResult<String> {
    match path {
        Some(path) => Ok(std::fs::read_to_string(expand_tilde(path, home))?),
        None => Ok(bundled.to_owned()),
    }
}

fn expand_tilde(path: &Path, home: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if raw == "~" {
        return home.to_path_buf();
    }
    if let Some(suffix) = raw.strip_prefix("~/") {
        return home.join(suffix);
    }
    path.to_path_buf()
}
