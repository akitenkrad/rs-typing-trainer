use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, ensure};
use bzip2::read::BzDecoder;
use chrono::{DateTime, NaiveDate, Utc};
use encoding_rs::SHIFT_JIS;
use flate2::{Compression, GzBuilder};
use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::bundle::{BundleGeneratedOptions, bundle_generated};
use crate::passage::{JapanesePassage, PassageSentence, merge_passages, render_ja_passages, select_work_passages};
use crate::{AozoraDocument, extract_aozora, extract_english_body, katakana_to_hiragana, load_scowl_words, stable_sample};

const EN_WORD_LIMIT: usize = 20_000;
const JA_WORD_LIMIT: usize = 12_000;
const JA_REVIEW_LIMIT: usize = 600;
const JA_SENTENCES_PER_WORK: usize = 15;
const SAMPLE_SEED: u64 = 0x5253_5459_5045_5034;
const LINDERA_VERSION: &str = "6.2.0";
const IPADIC_VERSION: &str = "mecab-ipadic-2.7.0-20250920";
const BLOCKLIST_EN: &str = include_str!("../blocklist_en.txt");
const IPADIC_COPYING: &str = include_str!("../licenses/IPADIC-COPYING.txt");
const REVIEWED_JA_WORDS: &str = include_str!("../reviewed/ja_words.tsv");
const REVIEWED_JA_SENTENCES: &str = include_str!("../reviewed/ja_sentences.tsv");
const JA_PHRASES: &str = include_str!("../phrases/ja_phrases.tsv");
/// The `[filters]` entry recorded for `ja_passages.tsv.gz`.
pub const JA_PASSAGES_FILTER: &str = "3-5 consecutive sentences of one paragraph, each meeting the ja_sentences conditions and overrides; joined without a separator; at most 160 characters; at most 8 per work, sampled with a fixed seed; unique; works listed in aozora_works.tsv.gz";

#[derive(Clone, Debug)]
pub struct GenerationOptions {
    pub input: PathBuf,
    pub extra_aozora: Option<PathBuf>,
    pub out: PathBuf,
    pub date: Option<NaiveDate>,
}

#[derive(Clone, Debug, Default)]
pub struct GenerationReport {
    pub en_words: usize,
    pub ja_words: usize,
    pub en_phrases: usize,
    pub ja_phrases: usize,
    pub en_sentences: usize,
    pub ja_sentences: usize,
    pub ja_passages: usize,
    pub phrase_reading_mismatches: usize,
    pub phrase_reading_mismatch_examples: Vec<String>,
    pub ruby_compared: usize,
    pub ruby_mismatches: usize,
    pub ruby_mismatch_examples: Vec<String>,
    pub missing_aozora_ids: Vec<String>,
}

#[derive(Clone, Debug)]
struct Work {
    id: String,
    author: String,
    title: String,
    input_by: String,
    document: AozoraDocument,
}

#[derive(Clone, Debug)]
struct JapaneseWord {
    surface: String,
    reading: String,
    count: u64,
    ruby_result: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct JapaneseSentence {
    text: String,
    reading: String,
    source_id: String,
    author: String,
}

impl AsRef<str> for JapaneseSentence {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct EnglishSentence {
    text: String,
    id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct JapanesePhrase {
    surface: String,
    reading: String,
    source_line: usize,
}

impl AsRef<str> for EnglishSentence {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct IpadicFields {
    pos: usize,
    pos1: usize,
    base_form: usize,
    reading: usize,
}

impl IpadicFields {
    pub(crate) fn from_segmenter(segmenter: &Segmenter) -> Result<Self> {
        let schema = &segmenter.dictionary.metadata.dictionary_schema;
        let field = |name: &str| schema.get_custom_field_index(name).with_context(|| format!("IPADIC schema lacks {name}"));
        Ok(Self {
            pos: field("part_of_speech")?,
            pos1: field("part_of_speech_subcategory_1")?,
            base_form: field("base_form")?,
            reading: field("reading")?,
        })
    }
}

pub fn generate(options: &GenerationOptions) -> Result<GenerationReport> {
    validate_inputs(&options.input)?;
    fs::create_dir_all(&options.out).with_context(|| format!("failed to create {}", options.out.display()))?;

    let blocklist = load_blocklist();
    let mut input_files = collect_input_files(&options.input)?;
    input_files.push(japanese_phrase_source_path());
    if let Some(extra) = &options.extra_aozora {
        input_files.extend(collect_aozora_input_files(extra)?);
    }
    input_files.sort();
    input_files.dedup();
    let generated_date = options.date.unwrap_or(max_modified_date(&input_files)?);
    let scowl_root = options.input.join("scowl/scowl-2020.12.07");
    let scowl = load_scowl_words(&scowl_root)?;
    let en_words = generate_english_words(&options.input, &scowl, &blocklist)?;

    let (works, missing_aozora_ids) = load_aozora_works(&options.input, options.extra_aozora.as_deref())?;
    let dictionary = load_dictionary("embedded://ipadic").context("failed to load embedded IPADIC")?;
    let segmenter = Segmenter::new(Mode::Normal, dictionary, None);
    let fields = IpadicFields::from_segmenter(&segmenter)?;
    let overrides_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("overrides");
    let word_overrides = load_overrides(&overrides_dir.join("ja_readings.tsv"))?;
    let mut ja_words = generate_japanese_words(&works, &segmenter, fields, &word_overrides)?;
    let (ruby_compared, ruby_mismatches, ruby_mismatch_examples) = compare_word_rubies(&mut ja_words, &works);

    let sentence_overrides = load_overrides(&overrides_dir.join("ja_sentences.tsv"))?;
    let ja_sentences = generate_japanese_sentences(&works, &segmenter, fields, &sentence_overrides)?;
    let ja_passages = generate_japanese_passages(&works, &segmenter, fields, &sentence_overrides)?;
    let en_sentences = generate_english_sentences(&options.input, &blocklist)?;
    let ja_phrases = parse_japanese_phrases(JA_PHRASES)?;
    let en_phrases = generate_english_phrases(&options.input, &blocklist)?;
    let phrase_mismatches = compare_phrase_readings(&ja_phrases, &segmenter, fields)?;
    let phrase_mismatch_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/regen-out/ja_phrases_mismatch.tsv");
    let phrase_mismatch_tsv = if phrase_mismatches.is_empty() {
        String::new()
    } else {
        format!("{}\n", phrase_mismatches.join("\n"))
    };
    write_if_changed(&phrase_mismatch_path, &phrase_mismatch_tsv)?;

    let en_words_tsv = render_en_words(&en_words);
    let reviewed_words = load_reviewed_pairs(REVIEWED_JA_WORDS)?;
    let reviewed_sentences = load_reviewed_pairs(REVIEWED_JA_SENTENCES)?;
    let ja_words_tsv = render_ja_words(&ja_words, &reviewed_words);
    let en_core = en_words.iter().take(2_000).map(|(word, _)| word.as_str()).collect::<BTreeSet<_>>();
    let en_sentences_tsv = render_en_sentences(&en_sentences, &en_core);
    let ja_sentences_tsv = render_ja_sentences(&ja_sentences, &reviewed_sentences);
    let en_phrases_tsv = render_en_sentences(&en_phrases, &en_core);
    let ja_phrases_tsv = render_japanese_phrases(&ja_phrases);
    let review_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("review");
    fs::create_dir_all(&review_dir).with_context(|| format!("failed to create {}", review_dir.display()))?;
    let review_words = render_ja_word_review(&ja_words);
    let review_sentences = render_ja_sentence_review(&ja_sentences);
    let notice = render_notice(&options.input, &works)?;
    let used_work_ids = ja_sentences.iter().map(|sentence| sentence.source_id.as_str()).collect::<BTreeSet<_>>();
    let aozora_works_tsv = render_aozora_works(
        works.iter().map(|work| (work.id.as_str(), work.author.as_str(), work.title.as_str())),
        &used_work_ids,
    );
    let aozora_works_count = aozora_works_tsv.lines().count();
    let ja_passages = ja_passages
        .into_iter()
        .filter(|passage| used_work_ids.contains(passage.source_id.as_str()))
        .collect::<Vec<_>>();
    let ja_passages_tsv = render_ja_passages(&ja_passages);

    let outputs = [
        ("en_words.tsv.gz", gzip(en_words_tsv.as_bytes())?, en_words.len()),
        ("ja_words.tsv.gz", gzip(ja_words_tsv.as_bytes())?, ja_words.len()),
        ("en_phrases.tsv.gz", gzip(en_phrases_tsv.as_bytes())?, en_phrases.len()),
        ("ja_phrases.tsv.gz", gzip(ja_phrases_tsv.as_bytes())?, ja_phrases.len()),
        ("en_sentences.tsv.gz", gzip(en_sentences_tsv.as_bytes())?, en_sentences.len()),
        ("ja_sentences.tsv.gz", gzip(ja_sentences_tsv.as_bytes())?, ja_sentences.len()),
        ("ja_passages.tsv.gz", gzip(ja_passages_tsv.as_bytes())?, ja_passages.len()),
        ("aozora_works.tsv.gz", gzip(aozora_works_tsv.as_bytes())?, aozora_works_count),
        ("NOTICE", notice.into_bytes(), 1),
    ];
    for (name, content, _) in &outputs {
        write_bytes_if_changed(&options.out.join(name), content)?;
    }
    write_if_changed(&review_dir.join("ja_words_top600.tsv"), &review_words)?;
    write_if_changed(&review_dir.join("ja_sentences_candidates.tsv"), &review_sentences)?;

    let manifest = render_manifest(&options.input, options.extra_aozora.as_deref(), generated_date, &input_files, &outputs)?;
    write_if_changed(&options.out.join("manifest.toml"), &manifest)?;
    let generated = Path::new(env!("CARGO_MANIFEST_DIR")).join("generated");
    if generated.join("bundle.toml").exists() {
        bundle_generated(&BundleGeneratedOptions {
            generated,
            out: options.out.clone(),
            report_out: Path::new(env!("CARGO_MANIFEST_DIR")).join("target/regen-out"),
        })?;
    }

    Ok(GenerationReport {
        en_words: en_words.len(),
        ja_words: ja_words.len(),
        en_phrases: en_phrases.len(),
        ja_phrases: ja_phrases.len(),
        en_sentences: en_sentences.len(),
        ja_sentences: ja_sentences.len(),
        ja_passages: ja_passages.len(),
        phrase_reading_mismatches: phrase_mismatches.len(),
        phrase_reading_mismatch_examples: phrase_mismatches.iter().take(10).cloned().collect(),
        ruby_compared,
        ruby_mismatches,
        ruby_mismatch_examples,
        missing_aozora_ids,
    })
}

#[derive(Clone, Debug)]
pub struct PassageGenerationOptions {
    pub input: PathBuf,
    pub extra_aozora: Option<PathBuf>,
    pub out: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct PassageGenerationReport {
    pub works: usize,
    pub passages: usize,
    pub sha256: String,
    pub manifest_updated: bool,
    pub missing_aozora_ids: Vec<String>,
}

/// Writes only `<out>/ja_passages.tsv.gz`, from the works listed in
/// `<out>/aozora_works.tsv.gz`. Every other bundled file is left untouched;
/// when `<out>/manifest.toml` exists, only its passage filter, its passage
/// output block, and its NOTICE hash are reconciled.
pub fn generate_passages(options: &PassageGenerationOptions) -> Result<PassageGenerationReport> {
    let selection = options.input.join("aozora/selection.tsv");
    ensure!(selection.exists(), "missing input: {}", selection.display());
    let works_table_path = options.out.join("aozora_works.tsv.gz");
    let mut works_table = String::new();
    flate2::read::GzDecoder::new(File::open(&works_table_path).with_context(|| format!("failed to open {}", works_table_path.display()))?)
        .read_to_string(&mut works_table)
        .with_context(|| format!("failed to read {}", works_table_path.display()))?;
    let listed = works_table
        .lines()
        .filter_map(|line| line.split('\t').next())
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();

    let (mut works, missing) = load_aozora_works(&options.input, options.extra_aozora.as_deref())?;
    works.retain(|work| listed.contains(&work.id));
    let missing_aozora_ids = missing.into_iter().filter(|id| listed.contains(id)).collect::<Vec<_>>();
    let dictionary = load_dictionary("embedded://ipadic").context("failed to load embedded IPADIC")?;
    let segmenter = Segmenter::new(Mode::Normal, dictionary, None);
    let fields = IpadicFields::from_segmenter(&segmenter)?;
    let overrides = load_overrides(&Path::new(env!("CARGO_MANIFEST_DIR")).join("overrides/ja_sentences.tsv"))?;
    let passages = generate_japanese_passages(&works, &segmenter, fields, &overrides)?;
    ensure!(!passages.is_empty(), "no Japanese passages survived");

    let bytes = gzip(render_ja_passages(&passages).as_bytes())?;
    let sha256 = sha256_bytes(&bytes);
    write_bytes_if_changed(&options.out.join("ja_passages.tsv.gz"), &bytes)?;
    let manifest = options.out.join("manifest.toml");
    let manifest_updated = manifest.exists();
    if manifest_updated {
        update_passage_manifest(&manifest, passages.len(), &sha256)?;
    }
    Ok(PassageGenerationReport {
        works: works.len(),
        passages: passages.len(),
        sha256,
        manifest_updated,
        missing_aozora_ids,
    })
}

/// Sets the `ja_passages` filter line, the `ja_passages.tsv.gz` output block
/// (placed after `ja_sentences.tsv.gz`), and the NOTICE hash, leaving every
/// other line as it is. Running it twice gives the same file.
pub fn update_passage_manifest(manifest_path: &Path, count: usize, sha256: &str) -> Result<()> {
    let source = fs::read_to_string(manifest_path).with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let notice_path = manifest_path.parent().unwrap_or_else(|| Path::new(".")).join("NOTICE");
    let notice_hash = notice_path.exists().then(|| sha256_file(&notice_path)).transpose()?;
    let filter_line = format!("ja_passages = \"{}\"", toml_escape(JA_PASSAGES_FILTER));
    let output_block = format!("[[outputs]]\npath = \"ja_passages.tsv.gz\"\ncount = {count}\nsha256 = \"{sha256}\"");
    let mut blocks = Vec::new();
    for block in source.trim_end().split("\n\n") {
        if block.contains("path = \"ja_passages.tsv.gz\"") {
            continue;
        }
        if block.starts_with("[filters]") {
            let mut lines = block
                .lines()
                .filter(|line| !line.starts_with("ja_passages = "))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let position = lines
                .iter()
                .position(|line| line.starts_with("ja_sentences = "))
                .map_or(lines.len(), |index| index + 1);
            lines.insert(position, filter_line.clone());
            blocks.push(lines.join("\n"));
            continue;
        }
        blocks.push(crate::font::update_notice_hash(block, notice_hash.as_deref()));
    }
    let position = blocks
        .iter()
        .position(|block| block.starts_with("[[outputs]]") && block.contains("path = \"ja_sentences.tsv.gz\""))
        .map_or(blocks.len(), |index| index + 1);
    blocks.insert(position, output_block);
    let mut output = blocks.join("\n\n");
    output.push('\n');
    write_bytes_if_changed(manifest_path, output.as_bytes())
}

fn validate_inputs(input: &Path) -> Result<()> {
    for relative in [
        "aozora/selection.tsv",
        "gutenberg",
        "scowl/scowl-2020.12.07/Copyright",
        "tatoeba/eng_sentences_CC0.tsv.bz2",
    ] {
        ensure!(input.join(relative).exists(), "missing input: {}", input.join(relative).display());
    }
    Ok(())
}

fn load_blocklist() -> BTreeSet<String> {
    BLOCKLIST_EN
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn generate_english_words(input: &Path, scowl: &BTreeSet<String>, blocklist: &BTreeSet<String>) -> Result<Vec<(String, u64)>> {
    let books_dir = input.join("gutenberg");
    let mut paths = fs::read_dir(&books_dir)
        .with_context(|| format!("failed to read {}", books_dir.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.retain(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("pg") && name.ends_with(".txt"))
    });
    paths.sort();
    ensure!(paths.len() == 30, "expected 30 English books, found {}", paths.len());

    let mut counts = BTreeMap::<String, u64>::new();
    for path in paths {
        let source = fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
        let body = extract_english_body(&source)?;
        for token in english_tokens(body) {
            if token.contains(['\'', '’']) {
                continue;
            }
            let word = token.to_ascii_lowercase();
            if !word.bytes().all(|byte| byte.is_ascii_lowercase())
                || (word.len() == 1 && word != "a" && word != "i")
                || !scowl.contains(&word)
                || blocklist.contains(&word)
            {
                continue;
            }
            *counts.entry(word).or_default() += 1;
        }
    }
    let tatoeba_path = input.join("tatoeba/eng_sentences_CC0.tsv.bz2");
    let reader = BufReader::new(BzDecoder::new(File::open(&tatoeba_path)?));
    for line in reader.lines() {
        let line = line?;
        let mut fields = line.splitn(4, '\t');
        let _id = fields.next();
        let language = fields.next();
        let text = fields.next();
        if language != Some("eng") {
            continue;
        }
        for token in english_tokens(text.unwrap_or_default()) {
            if token.contains(['\'', '’']) {
                continue;
            }
            let word = token.to_ascii_lowercase();
            if word.bytes().all(|byte| byte.is_ascii_lowercase())
                && (word.len() > 1 || matches!(word.as_str(), "a" | "i"))
                && scowl.contains(&word)
                && !blocklist.contains(&word)
            {
                *counts.entry(word).or_default() += 1;
            }
        }
    }
    for word in scowl {
        if !blocklist.contains(word) {
            counts.entry(word.clone()).or_default();
        }
    }
    let mut ranked = counts.into_iter().collect::<Vec<_>>();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    ranked.truncate(EN_WORD_LIMIT);
    Ok(ranked)
}

fn english_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !(character.is_ascii_alphabetic() || matches!(character, '\'' | '’')))
        .filter(|token| !token.is_empty())
}

fn load_aozora_works(input: &Path, extra: Option<&Path>) -> Result<(Vec<Work>, Vec<String>)> {
    let mut selections = vec![input.join("aozora")];
    if let Some(extra) = extra {
        selections.push(extra.to_path_buf());
    }
    let mut works_by_id = BTreeMap::new();
    let mut missing = BTreeSet::new();
    for root in selections {
        let selection_path = root.join("selection.tsv");
        let selection = fs::read_to_string(&selection_path).with_context(|| format!("failed to read {}", selection_path.display()))?;
        for (line_index, line) in selection.lines().enumerate() {
            let fields = line.split('\t').collect::<Vec<_>>();
            ensure!(fields.len() == 5, "selection.tsv line {} must have five fields", line_index + 1);
            let id = fields[0].to_owned();
            if works_by_id.contains_key(&id) {
                continue;
            }
            let zip_path = root.join("zips").join(format!("{id}.zip"));
            if !zip_path.exists() {
                missing.insert(id);
                continue;
            }
            let source = read_aozora_zip(&zip_path)?;
            works_by_id.insert(
                id.clone(),
                Work {
                    id: id.clone(),
                    author: fields[1].to_owned(),
                    title: fields[2].to_owned(),
                    input_by: fields[3].to_owned(),
                    document: extract_aozora(&source),
                },
            );
            missing.remove(&id);
        }
    }
    let mut works = works_by_id.into_values().collect::<Vec<_>>();
    ensure!(works.len() >= 72, "expected at least 72 Japanese works, found {}", works.len());
    works.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((works, missing.into_iter().collect()))
}

fn read_aozora_zip(path: &Path) -> Result<String> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut archive = ZipArchive::new(file).with_context(|| format!("failed to read {}", path.display()))?;
    let mut text_index = None;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if !entry.is_dir() && entry.name().to_ascii_lowercase().ends_with(".txt") {
            text_index = Some(index);
            break;
        }
    }
    let index = text_index.with_context(|| format!("{} contains no text file", path.display()))?;
    let mut entry = archive.by_index(index)?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    let (decoded, _, had_errors) = SHIFT_JIS.decode(&bytes);
    ensure!(!had_errors, "{} is not valid Shift_JIS", path.display());
    Ok(decoded.into_owned())
}

fn load_overrides(path: &Path) -> Result<BTreeMap<String, Option<String>>> {
    let source = fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
    let mut overrides = BTreeMap::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (surface, reading) = line
            .split_once('\t')
            .with_context(|| format!("{} line {} needs two fields", path.display(), index + 1))?;
        overrides.insert(surface.to_owned(), (reading != "-").then(|| katakana_to_hiragana(reading)));
    }
    Ok(overrides)
}

fn generate_japanese_words(
    works: &[Work],
    segmenter: &Segmenter,
    fields: IpadicFields,
    overrides: &BTreeMap<String, Option<String>>,
) -> Result<Vec<JapaneseWord>> {
    let mut counts = BTreeMap::<(String, String), u64>::new();
    let mut reading_cache = BTreeMap::<String, Option<String>>::new();
    for work in works {
        for line in work.document.body.lines() {
            let mut tokens = segmenter.segment(Cow::Borrowed(line))?;
            for token in &mut tokens {
                let details = token.details();
                let pos = detail(&details, fields.pos);
                let pos1 = detail(&details, fields.pos1);
                if !wanted_part_of_speech(pos, pos1) {
                    continue;
                }
                let base_form = detail(&details, fields.base_form).to_owned();
                let Some(reading) = base_form_reading(&base_form, segmenter, fields, &mut reading_cache)? else {
                    continue;
                };
                if !valid_japanese_word(&base_form, &reading) {
                    continue;
                }
                *counts.entry((base_form, reading)).or_default() += 1;
            }
        }
    }

    let mut overridden = BTreeMap::<(String, String), u64>::new();
    for ((surface, reading), count) in counts {
        match overrides.get(&surface) {
            Some(None) => {}
            Some(Some(replacement)) => *overridden.entry((surface, replacement.clone())).or_default() += count,
            None => *overridden.entry((surface, reading)).or_default() += count,
        }
    }
    let mut words = overridden
        .into_iter()
        .map(|((surface, reading), count)| JapaneseWord {
            surface,
            reading,
            count,
            ruby_result: "not-compared".to_owned(),
        })
        .collect::<Vec<_>>();
    words.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.surface.cmp(&right.surface))
            .then_with(|| left.reading.cmp(&right.reading))
    });
    words.truncate(JA_WORD_LIMIT);
    Ok(words)
}

fn detail<'a>(details: &'a [&str], index: usize) -> &'a str {
    details.get(index).copied().unwrap_or("*")
}

fn wanted_part_of_speech(pos: &str, pos1: &str) -> bool {
    (pos == "名詞" && matches!(pos1, "一般" | "サ変接続" | "形容動詞語幹")) || (matches!(pos, "動詞" | "形容詞") && pos1 == "自立") || pos == "副詞"
}

fn base_form_reading(
    base_form: &str,
    segmenter: &Segmenter,
    fields: IpadicFields,
    cache: &mut BTreeMap<String, Option<String>>,
) -> Result<Option<String>> {
    if let Some(cached) = cache.get(base_form) {
        return Ok(cached.clone());
    }
    let reading = ipadic_reading(base_form, segmenter, fields, false)?;
    cache.insert(base_form.to_owned(), reading.clone());
    Ok(reading)
}

fn valid_japanese_word(surface: &str, reading: &str) -> bool {
    surface != "*"
        && reading != "*"
        && !surface.is_empty()
        && reading.chars().all(is_reading_character)
        && (!reading.contains('ー') || surface.contains('ー'))
        && mora_count(reading) > 1
        && reading.chars().count() < 9
        && !reading.contains(['ゐ', 'ゑ'])
        && !contains_old_style(surface)
}

fn is_reading_character(character: char) -> bool {
    matches!(character, '\u{3041}'..='\u{3096}' | 'ー')
}

fn mora_count(reading: &str) -> usize {
    reading
        .chars()
        .filter(|character| !matches!(character, 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ'))
        .count()
}

fn contains_old_style(value: &str) -> bool {
    const OLD: &str = "亞惡壓圍爲醫壹榮衞驛圓緣艷鹽奧應歐毆穩假價畫會囘壞懷樂陷氣戲據擧峽挾狹曉區驅勳徑惠溪經繼莖螢輕鷄藝缺儉劍圈檢權獻縣險顯驗嚴效廣恆鑛號國黑濟齋劑册蠶慘贊殘絲齒兒辭濕實舍寫釋壽收從澁獸縱肅處敍將燒稱證乘剩壤孃條淨疊讓釀眞盡圖粹醉隨髓數樞瀨聲齊靜竊攝專戰淺潛纖踐錢禪曾雙壯搜插巢爭瘦總聰莊裝騷增藏臟屬續墮體對帶滯臺瀧擇澤單膽團彈斷癡遲晝鑄廳鎭塚遞鐵轉點傳黨盜燈當鬪德獨讀屆貳惱腦霸廢拜賣麥發髮拔蠻祕濱拂佛竝變邊辨瓣辯舖步穗寶峯豐沒萬滿默藥譯豫餘與譽搖樣謠來覽龍兩獵綠鄰凜壘淚類禮勵靈齡戀爐勞樓灣";
    value.chars().any(|character| OLD.contains(character))
}

fn compare_word_rubies(words: &mut [JapaneseWord], works: &[Work]) -> (usize, usize, Vec<String>) {
    let mut rubies = BTreeMap::<String, BTreeSet<String>>::new();
    for work in works {
        for (surface, readings) in &work.document.rubies {
            rubies.entry(surface.clone()).or_default().extend(readings.iter().cloned());
        }
    }
    let mut compared = 0;
    let mut mismatches = 0;
    let mut examples = Vec::new();
    for word in words {
        let Some(ruby_readings) = rubies.get(&word.surface) else {
            word.ruby_result = "no-ruby".to_owned();
            continue;
        };
        compared += 1;
        if ruby_readings.contains(&word.reading) {
            word.ruby_result = "match".to_owned();
        } else {
            mismatches += 1;
            let joined = ruby_readings.iter().cloned().collect::<Vec<_>>().join(",");
            word.ruby_result = format!("mismatch:{joined}");
            if examples.len() < 10 {
                examples.push(format!("{}\t{}\t{joined}", word.surface, word.reading));
            }
        }
    }
    (compared, mismatches, examples)
}

fn generate_japanese_sentences(
    works: &[Work],
    segmenter: &Segmenter,
    fields: IpadicFields,
    overrides: &BTreeMap<String, Option<String>>,
) -> Result<Vec<JapaneseSentence>> {
    let mut all = BTreeMap::<String, JapaneseSentence>::new();
    for work in works {
        let mut candidates = Vec::new();
        for (start, text) in sentence_slices(&work.document.body) {
            if !valid_sentence_text_shape(text) || work.document.has_gaiji_in(start, start + text.len()) {
                continue;
            }
            let Some(generated) = sentence_reading(&work.document, start, text, segmenter, fields)? else {
                continue;
            };
            let reading = match overrides.get(text) {
                Some(None) => continue,
                Some(Some(reading)) => reading.clone(),
                None => generated,
            };
            if !valid_sentence_reading(text, &reading) {
                continue;
            }
            candidates.push(JapaneseSentence {
                text: text.to_owned(),
                reading,
                source_id: work.id.clone(),
                author: work.author.clone(),
            });
        }
        candidates.sort();
        candidates.dedup_by(|left, right| left.text == right.text);
        for sentence in stable_sample(&candidates, JA_SENTENCES_PER_WORK, SAMPLE_SEED ^ crate::fnv1a(work.id.as_bytes(), 0)) {
            all.entry(sentence.text.clone()).or_insert(sentence);
        }
    }
    let selected = all.into_values().collect::<Vec<_>>();
    ensure!(selected.len() >= 3_000, "only {} Japanese sentence candidates survived", selected.len());
    Ok(selected)
}

/// The text conditions shared by sentences and the sentences of a passage:
/// 15–45 characters, allowed characters only, ends with `。`, balanced quotes.
pub fn valid_sentence_text_shape(text: &str) -> bool {
    sentence_text_problems(text).is_empty()
}

/// The reading conditions shared by sentences and the sentences of a passage.
pub(crate) fn valid_sentence_reading(text: &str, reading: &str) -> bool {
    sentence_reading_problems(text, reading).is_empty()
}

/// Why a sentence text or reading fails the sentence conditions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SentenceProblem {
    /// Character count outside 15–45.
    Length(usize),
    /// Characters outside the allowed set, in first-occurrence order.
    ForbiddenCharacters(Vec<char>),
    MissingFinalPeriod,
    UnbalancedQuotes,
    /// Reading characters other than hiragana, `ー`, and `、。「」`.
    ReadingCharacters(Vec<char>),
    /// The reading uses `ゐ` or `ゑ`.
    ObsoleteKana,
    /// The counts of `ー` in the text and in the reading differ.
    LongVowelCount {
        text: usize,
        reading: usize,
    },
}

/// Every reason `text` fails [`valid_sentence_text_shape`]; empty when it passes.
pub(crate) fn sentence_text_problems(text: &str) -> Vec<SentenceProblem> {
    sentence_text_problems_with_long_vowel_mark(text, false)
}

/// Every reason generated sentence text fails its conditions. Unlike bundled
/// Aozora text, generated sentence text may contain U+30FC (`ー`).
pub(crate) fn generated_sentence_text_problems(text: &str) -> Vec<SentenceProblem> {
    sentence_text_problems_with_long_vowel_mark(text, true)
}

fn sentence_text_problems_with_long_vowel_mark(text: &str, allow_long_vowel_mark: bool) -> Vec<SentenceProblem> {
    let mut problems = Vec::new();
    let length = text.chars().count();
    if !(15..=45).contains(&length) {
        problems.push(SentenceProblem::Length(length));
    }
    let forbidden = distinct_chars(
        text.chars()
            .filter(|character| !is_sentence_text_character(*character) && !(allow_long_vowel_mark && *character == 'ー')),
    );
    if !forbidden.is_empty() {
        problems.push(SentenceProblem::ForbiddenCharacters(forbidden));
    }
    if !text.ends_with('。') {
        problems.push(SentenceProblem::MissingFinalPeriod);
    }
    if !balanced_quotes(text) {
        problems.push(SentenceProblem::UnbalancedQuotes);
    }
    problems
}

/// Every reason `reading` fails [`valid_sentence_reading`]; empty when it passes.
pub(crate) fn sentence_reading_problems(text: &str, reading: &str) -> Vec<SentenceProblem> {
    let mut problems = Vec::new();
    let forbidden = distinct_chars(
        reading
            .chars()
            .filter(|character| !(is_reading_character(*character) || matches!(character, '、' | '。' | '「' | '」'))),
    );
    if !forbidden.is_empty() {
        problems.push(SentenceProblem::ReadingCharacters(forbidden));
    }
    if reading.contains(['ゐ', 'ゑ']) {
        problems.push(SentenceProblem::ObsoleteKana);
    }
    let text_long = text.matches('ー').count();
    let reading_long = reading.matches('ー').count();
    if text_long != reading_long {
        problems.push(SentenceProblem::LongVowelCount {
            text: text_long,
            reading: reading_long,
        });
    }
    problems
}

fn distinct_chars(characters: impl Iterator<Item = char>) -> Vec<char> {
    let mut result = Vec::new();
    for character in characters {
        if !result.contains(&character) {
            result.push(character);
        }
    }
    result
}

fn generate_japanese_passages(
    works: &[Work],
    segmenter: &Segmenter,
    fields: IpadicFields,
    overrides: &BTreeMap<String, Option<String>>,
) -> Result<Vec<JapanesePassage>> {
    let mut per_work = Vec::with_capacity(works.len());
    for work in works {
        let body = &work.document.body;
        let mut sentences = Vec::new();
        let mut line = 0;
        let mut counted_to = 0;
        for (start, text) in sentence_slices(body) {
            line += body[counted_to..start].matches('\n').count();
            counted_to = start;
            let reading = if valid_sentence_text_shape(text) && !work.document.has_gaiji_in(start, start + text.len()) {
                sentence_reading(&work.document, start, text, segmenter, fields)?
            } else {
                None
            };
            sentences.push(PassageSentence {
                text: text.to_owned(),
                reading,
                line,
                start,
            });
        }
        per_work.push(select_work_passages(&work.id, &work.author, &sentences, overrides));
    }
    Ok(merge_passages(per_work))
}

fn sentence_slices(body: &str) -> Vec<(usize, &str)> {
    let mut result = Vec::new();
    let mut start = 0;
    for (index, character) in body.char_indices() {
        if character != '。' {
            continue;
        }
        let end = index + character.len_utf8();
        let raw = &body[start..end];
        let trimmed = raw.trim_matches(|character: char| character.is_whitespace() || character == '　');
        if !trimmed.is_empty() {
            let leading = raw.find(trimmed).unwrap_or(0);
            result.push((start + leading, trimmed));
        }
        start = end;
    }
    result
}

fn is_sentence_text_character(character: char) -> bool {
    matches!(
        character,
        '\u{3041}'..='\u{3096}'
            | '\u{30a1}'..='\u{30fa}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '々'
            | '、'
            | '。'
            | '「'
            | '」'
    )
}

fn balanced_quotes(text: &str) -> bool {
    let mut depth = 0_i32;
    for character in text.chars() {
        match character {
            '「' => depth += 1,
            '」' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn sentence_reading(
    document: &AozoraDocument,
    sentence_start: usize,
    text: &str,
    segmenter: &Segmenter,
    fields: IpadicFields,
) -> Result<Option<String>> {
    let sentence_end = sentence_start + text.len();
    let mut ruby_spans = document
        .ruby_spans
        .iter()
        .filter(|span| span.start >= sentence_start && span.end <= sentence_end)
        .collect::<Vec<_>>();
    ruby_spans.sort_by_key(|span| span.start);
    let mut reading = String::new();
    let mut cursor = 0;
    for span in ruby_spans {
        let start = span.start - sentence_start;
        let end = span.end - sentence_start;
        if start < cursor || end > text.len() {
            continue;
        }
        let Some(segment_reading) = ipadic_reading(&text[cursor..start], segmenter, fields, true)? else {
            return Ok(None);
        };
        reading.push_str(&segment_reading);
        reading.push_str(&span.reading);
        cursor = end;
    }
    let Some(segment_reading) = ipadic_reading(&text[cursor..], segmenter, fields, true)? else {
        return Ok(None);
    };
    reading.push_str(&segment_reading);
    Ok(Some(reading))
}

fn ipadic_reading(text: &str, segmenter: &Segmenter, fields: IpadicFields, preserve_particles: bool) -> Result<Option<String>> {
    Ok(ipadic_read_tokens(text, segmenter, fields, preserve_particles)?
        .iter()
        .map(|token| token.reading.as_deref())
        .collect())
}

/// One IPADIC token with the reading the sentence rules give it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReadToken {
    pub surface: String,
    pub pos: String,
    /// Reading under the sentence rules: IPADIC `reading` in hiragana, the
    /// written particles `は`/`へ`/`を`, and written punctuation kept as is.
    /// `None` when IPADIC gives `*`.
    pub reading: Option<String>,
}

/// Segments `text` and reads every token with the sentence rules. This is the
/// single implementation of those rules; [`ipadic_reading`] concatenates it.
pub(crate) fn ipadic_read_tokens(text: &str, segmenter: &Segmenter, fields: IpadicFields, preserve_particles: bool) -> Result<Vec<ReadToken>> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    let mut tokens = segmenter.segment(Cow::Borrowed(text))?;
    for token in &mut tokens {
        let surface = token.surface.to_string();
        if matches!(surface.as_str(), "、" | "。" | "「" | "」" | "！" | "？") {
            result.push(ReadToken {
                reading: Some(surface.clone()),
                surface,
                pos: "記号".to_owned(),
            });
            continue;
        }
        let details = token.details();
        let pos = detail(&details, fields.pos).to_owned();
        let token_reading = detail(&details, fields.reading);
        let reading = if token_reading == "*" {
            None
        } else if preserve_particles && pos == "助詞" && matches!(surface.as_str(), "は" | "へ" | "を") {
            Some(surface.clone())
        } else {
            Some(katakana_to_hiragana(token_reading))
        };
        result.push(ReadToken { surface, pos, reading });
    }
    Ok(result)
}

fn generate_english_sentences(input: &Path, blocklist: &BTreeSet<String>) -> Result<Vec<EnglishSentence>> {
    generate_english_texts(input, blocklist, prepare_english_sentence, 15_000, "sentence")
}

fn generate_english_phrases(input: &Path, blocklist: &BTreeSet<String>) -> Result<Vec<EnglishSentence>> {
    generate_english_texts(input, blocklist, prepare_english_phrase, 8_000, "phrase")
}

fn generate_english_texts(
    input: &Path,
    blocklist: &BTreeSet<String>,
    prepare: for<'a> fn(&'a str) -> Option<Cow<'a, str>>,
    minimum: usize,
    label: &str,
) -> Result<Vec<EnglishSentence>> {
    let path = input.join("tatoeba/eng_sentences_CC0.tsv.bz2");
    let file = File::open(&path).with_context(|| format!("failed to open {}", path.display()))?;
    let decoder = BzDecoder::new(file);
    let reader = BufReader::new(decoder);
    let mut unique = BTreeMap::<String, EnglishSentence>::new();
    for (index, line) in reader.lines().enumerate() {
        let line = line.with_context(|| format!("failed to decode {} line {}", path.display(), index + 1))?;
        let fields = line.splitn(4, '\t').collect::<Vec<_>>();
        ensure!(fields.len() == 4, "{} line {} must have four fields", path.display(), index + 1);
        let Some(text) = prepare(fields[2]) else {
            continue;
        };
        if fields[1] != "eng" || contains_blocklisted_word(&text, blocklist) {
            continue;
        }
        unique.entry(text.to_string()).or_insert_with(|| EnglishSentence {
            text: text.into_owned(),
            id: fields[0].to_owned(),
        });
    }
    let selected = unique.into_values().collect::<Vec<_>>();
    ensure!(selected.len() >= minimum, "only {} English {label} candidates survived", selected.len());
    Ok(selected)
}

pub fn prepare_english_sentence(text: &str) -> Option<Cow<'_, str>> {
    prepare_english_text(text, 30..=90)
}

pub fn prepare_english_phrase(text: &str) -> Option<Cow<'_, str>> {
    prepare_english_text(text, 10..=29)
}

fn prepare_english_text(text: &str, length_range: std::ops::RangeInclusive<usize>) -> Option<Cow<'_, str>> {
    let text = remove_surrounding_dialogue_quotes(text).map_or(Cow::Borrowed(text), Cow::Owned);
    let length = text.chars().count();
    (length_range.contains(&length) && text.bytes().all(|byte| (0x20..=0x7e).contains(&byte))).then_some(text)
}

pub fn prepare_japanese_phrases(source: &str) -> Result<String> {
    Ok(render_japanese_phrases(&parse_japanese_phrases(source)?))
}

fn parse_japanese_phrases(source: &str) -> Result<Vec<JapanesePhrase>> {
    let mut phrases = Vec::new();
    let mut surfaces = BTreeSet::new();
    let mut readings = BTreeSet::new();
    for (index, line) in source.lines().enumerate() {
        let line_number = index + 1;
        let fields = line.split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 2, "Japanese phrase line {line_number} must have two fields");
        let surface = fields[0];
        let reading = fields[1];
        if let Some(problem) = phrase_row_problems(surface, reading).into_iter().next() {
            let what = match problem {
                PhraseProblem::EmptySurface => "has an empty surface",
                PhraseProblem::EmptyReading => "has an empty reading",
                PhraseProblem::SurfaceCharacters(_) => "has a forbidden surface character",
                PhraseProblem::ReadingCharacters(_) => "has a forbidden reading character",
                PhraseProblem::ReadingLength(_) => "reading must have 6-20 characters",
            };
            anyhow::bail!("Japanese phrase line {line_number} {what}");
        }
        ensure!(surfaces.insert(surface), "Japanese phrase line {line_number} duplicates a surface");
        ensure!(readings.insert(reading), "Japanese phrase line {line_number} duplicates a reading");
        phrases.push(JapanesePhrase {
            surface: surface.to_owned(),
            reading: reading.to_owned(),
            source_line: line_number,
        });
    }
    ensure!(!phrases.is_empty(), "Japanese phrase source contains no rows");
    phrases.sort_by_key(|phrase| (phrase.reading.chars().count(), phrase.source_line));
    Ok(phrases)
}

/// Why one phrase row fails the phrase conditions (uniqueness aside).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PhraseProblem {
    EmptySurface,
    EmptyReading,
    /// ASCII alphanumerics or punctuation, whitespace, or `、`/`。` in the surface.
    SurfaceCharacters(Vec<char>),
    /// Reading characters other than hiragana, `ー`, `！`, and `？`.
    ReadingCharacters(Vec<char>),
    /// Reading character count outside 6–20.
    ReadingLength(usize),
}

/// Every reason one phrase row fails, in the order the source parser checks
/// them; empty when the row passes. Uniqueness is checked across rows.
pub(crate) fn phrase_row_problems(surface: &str, reading: &str) -> Vec<PhraseProblem> {
    let mut problems = Vec::new();
    if surface.is_empty() {
        problems.push(PhraseProblem::EmptySurface);
    }
    if reading.is_empty() {
        problems.push(PhraseProblem::EmptyReading);
    }
    let surface_forbidden = distinct_chars(surface.chars().filter(|character| {
        character.is_ascii_alphanumeric() || character.is_ascii_punctuation() || character.is_whitespace() || matches!(character, '、' | '。')
    }));
    if !surface_forbidden.is_empty() {
        problems.push(PhraseProblem::SurfaceCharacters(surface_forbidden));
    }
    let reading_forbidden = distinct_chars(
        reading
            .chars()
            .filter(|character| !matches!(character, '\u{3041}'..='\u{3096}' | 'ー' | '！' | '？')),
    );
    if !reading_forbidden.is_empty() {
        problems.push(PhraseProblem::ReadingCharacters(reading_forbidden));
    }
    let length = reading.chars().count();
    if !reading.is_empty() && !(6..=20).contains(&length) {
        problems.push(PhraseProblem::ReadingLength(length));
    }
    problems
}

/// The IPADIC comparison applied to authored phrase readings: both sides are
/// compared after katakana is converted to hiragana.
pub(crate) fn phrase_readings_match(authored: &str, ipadic: &str) -> bool {
    katakana_to_hiragana(authored) == katakana_to_hiragana(ipadic)
}

fn render_japanese_phrases(phrases: &[JapanesePhrase]) -> String {
    phrases
        .iter()
        .enumerate()
        .map(|(index, phrase)| format!("{}\t{}\t{}\tcore\n", phrase.surface, phrase.reading, index + 1))
        .collect()
}

fn compare_phrase_readings(phrases: &[JapanesePhrase], segmenter: &Segmenter, fields: IpadicFields) -> Result<Vec<String>> {
    let mut mismatches = Vec::new();
    for phrase in phrases {
        let ipadic = ipadic_reading(&phrase.surface, segmenter, fields, true)?.unwrap_or_else(|| "*".to_owned());
        if !phrase_readings_match(&phrase.reading, &ipadic) {
            mismatches.push(format!("{}\t{}\t{}\t{}", phrase.source_line, phrase.surface, phrase.reading, ipadic));
        }
    }
    mismatches.sort_by_key(|line| {
        line.split_once('\t')
            .and_then(|(number, _)| number.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });
    Ok(mismatches)
}

fn remove_surrounding_dialogue_quotes(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }

    let mut cursor = 0;
    let mut parts = Vec::new();
    loop {
        cursor += 1;
        let content_start = cursor;
        while cursor < bytes.len() && bytes[cursor] != b'"' {
            cursor += 1;
        }
        if cursor == bytes.len() {
            return None;
        }
        parts.push(text[content_start..cursor].trim());
        cursor += 1;
        if cursor == bytes.len() {
            return Some(parts.join(" "));
        }
        if bytes[cursor] != b' ' {
            return None;
        }
        while cursor < bytes.len() && bytes[cursor] == b' ' {
            cursor += 1;
        }
        if cursor == bytes.len() || bytes[cursor] != b'"' {
            return None;
        }
    }
}

fn contains_blocklisted_word(text: &str, blocklist: &BTreeSet<String>) -> bool {
    english_tokens(text).any(|token| blocklist.contains(&token.to_ascii_lowercase()))
}

fn render_en_words(words: &[(String, u64)]) -> String {
    words
        .iter()
        .enumerate()
        .map(|(index, (word, _))| {
            format!(
                "{}\t{}\t{}\n",
                if word == "i" { "I" } else { word },
                index + 1,
                if index < 2_000 { "core" } else { "ext" }
            )
        })
        .collect()
}

fn render_ja_words(words: &[JapaneseWord], reviewed: &BTreeSet<(String, String)>) -> String {
    words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            let tier = if reviewed.contains(&(word.surface.clone(), word.reading.clone())) {
                "core"
            } else {
                "ext"
            };
            format!("{}\t{}\t{}\t{}\n", word.surface, word.reading, index + 1, tier)
        })
        .collect()
}

fn render_ja_word_review(words: &[JapaneseWord]) -> String {
    words
        .iter()
        .take(JA_REVIEW_LIMIT)
        .enumerate()
        .map(|(index, word)| format!("{}\t{}\t{}\t{}\n", word.surface, word.reading, index + 1, word.ruby_result))
        .collect()
}

fn render_en_sentences(sentences: &[EnglishSentence], core_words: &BTreeSet<&str>) -> String {
    sentences
        .iter()
        .map(|sentence| {
            let is_core = english_tokens(&sentence.text).all(|token| {
                let word = token.to_ascii_lowercase();
                !word.contains(['\'', '’']) && core_words.contains(word.as_str())
            });
            format!("{}\t{}\t{}\n", sentence.text, sentence.id, if is_core { "core" } else { "ext" })
        })
        .collect()
}

fn render_ja_sentences(sentences: &[JapaneseSentence], reviewed: &BTreeSet<(String, String)>) -> String {
    sentences
        .iter()
        .map(|sentence| {
            let tier = if reviewed.contains(&(sentence.text.clone(), sentence.reading.clone())) {
                "core"
            } else {
                "ext"
            };
            format!(
                "{}\t{}\t{}\t{}\t{}\n",
                sentence.text, sentence.reading, sentence.source_id, sentence.author, tier
            )
        })
        .collect()
}

fn render_ja_sentence_review(sentences: &[JapaneseSentence]) -> String {
    sentences
        .iter()
        .map(|sentence| format!("{}\t{}\t{}\n", sentence.text, sentence.reading, sentence.source_id))
        .collect()
}

/// The Aozora Bunko work table bundled next to `ja_sentences.tsv.gz`:
/// `id<TAB>author<TAB>title`, one row per work that a bundled sentence cites,
/// ordered by work id. The app reads it to show a sentence's source.
pub fn render_aozora_works<'a>(works: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>, used_ids: &BTreeSet<&str>) -> String {
    let mut rows = BTreeMap::new();
    for (id, author, title) in works {
        if used_ids.contains(id) {
            rows.entry(id).or_insert((author, title));
        }
    }
    rows.into_iter()
        .map(|(id, (author, title))| format!("{id}\t{author}\t{title}\n"))
        .collect()
}

/// Builds the work table from `aozora_selection.tsv`
/// (`id<TAB>author<TAB>title<TAB>input by<TAB>URL`) and an uncompressed
/// `ja_sentences.tsv` (`text<TAB>reading<TAB>id<TAB>author<TAB>tier`), failing
/// when a sentence cites a work the selection does not list.
pub fn aozora_works_from_selection(selection: &str, sentences: &str) -> Result<String> {
    let mut works = Vec::new();
    for (index, line) in selection.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 5, "selection.tsv line {} must have five fields", index + 1);
        works.push((fields[0], fields[1], fields[2]));
    }
    let mut used = BTreeSet::new();
    for (index, line) in sentences.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 5, "ja_sentences.tsv line {} must have five fields", index + 1);
        used.insert(fields[2]);
    }
    let known = works.iter().map(|(id, _, _)| *id).collect::<BTreeSet<_>>();
    let missing = used.difference(&known).copied().collect::<Vec<_>>();
    ensure!(missing.is_empty(), "works missing from selection.tsv: {}", missing.join(", "));
    Ok(render_aozora_works(works, &used))
}

fn load_reviewed_pairs(source: &str) -> Result<BTreeSet<(String, String)>> {
    let mut pairs = BTreeSet::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (text, reading) = line
            .split_once('\t')
            .with_context(|| format!("reviewed list line {} needs two fields", index + 1))?;
        pairs.insert((text.to_owned(), reading.to_owned()));
    }
    Ok(pairs)
}

fn render_notice(input: &Path, works: &[Work]) -> Result<String> {
    let scowl = fs::read_to_string(input.join("scowl/scowl-2020.12.07/Copyright"))?;
    let books = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("sources/public_domain_books.tsv"))?;
    let mut notice = String::from("rs-typing-trainer bundled data notices\n\nSCOWL\n=====\n\n");
    notice.push_str(scowl.trim_end());
    notice.push_str("\n\n\nIPADIC\n======\n\n");
    notice.push_str(IPADIC_COPYING.trim_end());
    notice.push_str("\n\n\nJapanese public-domain works\n============================\n\n");
    notice.push_str("Japanese sentences and passages were taken from these works as published by Aozora Bunko (https://www.aozora.gr.jp/).\n\n");
    notice.push_str("Title\tAuthor\tInput by\n");
    for work in works {
        notice.push_str(&format!("{}\t{}\t{}\n", work.title, work.author, work.input_by));
    }
    notice.push_str("\nPublic-domain English books\n===========================\n\nTitle\tAuthor\n");
    for line in books.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')) {
        let fields = line.split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 3, "public_domain_books.tsv needs three fields");
        notice.push_str(&format!("{}\t{}\n", fields[1], fields[2]));
    }
    notice.push_str("\nTatoeba\n=======\n\nEnglish sentences and phrases were selected from the CC0 export from tatoeba.org.\n");
    notice.push_str(
        "\nJapanese phrases\n================\n\nJapanese phrases were written for this project and are distributed under the same license as the repository.\n",
    );
    Ok(notice)
}

fn collect_input_files(input: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for directory in ["aozora", "gutenberg", "scowl/scowl-2020.12.07/final", "tatoeba"] {
        collect_files_recursive(&input.join(directory), &mut files)?;
    }
    files.push(input.join("scowl/scowl-2020.12.07/Copyright"));
    files.sort();
    files.dedup();
    files.retain(|path| {
        let relative = path.strip_prefix(input).unwrap_or(path);
        let value = relative.to_string_lossy();
        value == "aozora/selection.tsv"
            || (value.starts_with("aozora/zips/") && value.ends_with(".zip"))
            || (value.starts_with("gutenberg/pg") && value.ends_with(".txt"))
            || value == "scowl/scowl-2020.12.07/Copyright"
            || requested_scowl_path(&value)
            || value == "tatoeba/eng_sentences_CC0.tsv.bz2"
    });
    Ok(files)
}

fn collect_aozora_input_files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    collect_files_recursive(root, &mut files)?;
    files.retain(|path| {
        path.as_path() == root.join("selection.tsv")
            || path.parent().is_some_and(|parent| parent == root.join("zips")) && path.extension().is_some_and(|extension| extension == "zip")
    });
    Ok(files)
}

fn collect_files_recursive(path: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    if path.is_file() {
        files.push(path.to_path_buf());
        return Ok(());
    }
    for entry in fs::read_dir(path).with_context(|| format!("failed to read {}", path.display()))? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, files)?;
        } else if path.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

fn requested_scowl_path(value: &str) -> bool {
    ["english-words", "american-words"].iter().any(|family| {
        [10, 20, 35, 40, 50, 60]
            .iter()
            .any(|level| value.ends_with(&format!("final/{family}.{level}")))
    })
}

fn max_modified_date(files: &[PathBuf]) -> Result<NaiveDate> {
    let newest = files
        .iter()
        .map(|path| fs::metadata(path).and_then(|metadata| metadata.modified()))
        .collect::<std::io::Result<Vec<SystemTime>>>()?
        .into_iter()
        .max()
        .context("input has no files")?;
    Ok(DateTime::<Utc>::from(newest).date_naive())
}

fn render_manifest(
    input: &Path,
    extra_aozora: Option<&Path>,
    generated_date: NaiveDate,
    input_files: &[PathBuf],
    outputs: &[(&str, Vec<u8>, usize)],
) -> Result<String> {
    let mut manifest = format!(
        "generated_date = \"{generated_date}\"\nlindera_version = \"{LINDERA_VERSION}\"\ndictionary = \"{IPADIC_VERSION}\"\ndictionary_license = \"NAIST and ICOT terms\"\n\n[filters]\nen_words = \"SCOWL levels 10,20,35,40,50,60; ASCII letters; no apostrophes; top 20000 by public-domain books and Tatoeba CC0 frequency; blocklist\"\nja_words = \"selected IPADIC POS; base forms reanalyzed for readings; 2-8 mora; no old kana or old-style glyphs; top 12000 by corpus frequency\"\nen_phrases = \"CC0; surrounding dialogue quotes removed; 10-29 characters; printable ASCII; unique; blocklist; all matching rows\"\nja_phrases = \"project-original phrases; 6-20 reading characters; no ASCII alphanumerics, whitespace, or sentence punctuation in surfaces; unique surfaces and readings\"\nen_sentences = \"CC0; surrounding dialogue quotes removed; 30-90 characters; printable ASCII; unique; blocklist; all matching rows\"\nja_sentences = \"15-45 characters; allowed Japanese characters and punctuation; balanced quotes; no gaiji or unknown readings; at most 15 per work\"\nja_passages = \"{JA_PASSAGES_FILTER}\"\n"
    );
    for path in input_files {
        let relative = if path == &japanese_phrase_source_path() {
            "phrases/ja_phrases.tsv".to_owned()
        } else if let Ok(relative) = path.strip_prefix(input) {
            let value = relative.to_string_lossy();
            if let Some(number) = value.strip_prefix("gutenberg/pg").and_then(|value| value.strip_suffix(".txt")) {
                format!("pd_books/{number}.txt")
            } else {
                value.into_owned()
            }
        } else if let Some(extra) = extra_aozora {
            format!("aozora/{}", path.strip_prefix(extra).unwrap_or(path).to_string_lossy())
        } else {
            path.file_name().unwrap_or_default().to_string_lossy().into_owned()
        };
        manifest.push_str(&format!(
            "\n[[inputs]]\npath = \"{}\"\nsha256 = \"{}\"\n",
            toml_escape(&relative),
            sha256_file(path)?
        ));
    }
    for (name, content, count) in outputs {
        manifest.push_str(&format!(
            "\n[[outputs]]\npath = \"{}\"\ncount = {}\nsha256 = \"{}\"\n",
            toml_escape(name),
            count,
            sha256_bytes(content)
        ));
    }
    Ok(manifest)
}

fn japanese_phrase_source_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("phrases/ja_phrases.tsv")
}

fn toml_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn write_if_changed(path: &Path, content: &str) -> Result<()> {
    write_bytes_if_changed(path, content.as_bytes())
}

fn gzip(content: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzBuilder::new().mtime(0).write(Vec::new(), Compression::best());
    encoder.write_all(content)?;
    Ok(encoder.finish()?)
}

fn write_bytes_if_changed(path: &Path, content: &[u8]) -> Result<()> {
    if fs::read(path).ok().as_deref() == Some(content) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", path.extension().and_then(|value| value.to_str()).unwrap_or("data")));
    fs::write(&temporary, content).with_context(|| format!("failed to write {}", temporary.display()))?;
    fs::rename(&temporary, path).with_context(|| format!("failed to replace {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ipadic_segmenter() -> Segmenter {
        let dictionary = load_dictionary("embedded://ipadic").unwrap();
        Segmenter::new(Mode::Normal, dictionary, None)
    }

    #[test]
    fn sentence_reading_uses_ipadic_reading_not_pronunciation() {
        let segmenter = ipadic_segmenter();
        let fields = IpadicFields::from_segmenter(&segmenter).unwrap();

        for (text, expected) in [
            ("向うへ行こうよ", "むこうへいこうよ"),
            ("尊敬する", "そんけいする"),
            ("東京", "とうきょう"),
            ("銭湯", "せんとう"),
        ] {
            assert_eq!(ipadic_reading(text, &segmenter, fields, true).unwrap(), Some(expected.to_owned()));
        }
    }

    #[test]
    fn base_form_is_reanalyzed_for_its_own_reading() {
        let segmenter = ipadic_segmenter();
        let fields = IpadicFields::from_segmenter(&segmenter).unwrap();
        let mut tokens = segmenter.segment(Cow::Borrowed("行った")).unwrap();
        let verb = tokens.iter_mut().find(|token| token.surface.as_ref() == "行っ").unwrap();
        let base_form = detail(&verb.details(), fields.base_form).to_owned();
        let mut cache = BTreeMap::new();

        assert_eq!(base_form, "行く");
        assert_eq!(
            base_form_reading(&base_form, &segmenter, fields, &mut cache).unwrap(),
            Some("いく".to_owned())
        );
    }

    #[test]
    fn unknown_ipadic_reading_is_rejected() {
        let segmenter = ipadic_segmenter();
        let fields = IpadicFields::from_segmenter(&segmenter).unwrap();

        assert_eq!(ipadic_reading("ゔゔゔ", &segmenter, fields, true).unwrap(), None);
    }
}
