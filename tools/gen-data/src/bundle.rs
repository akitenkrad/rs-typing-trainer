//! Bundles reviewed LLM-generated Japanese prompts without regenerating any
//! of the existing Aozora Bunko-derived datasets.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, GzBuilder, read::GzDecoder};
use sha2::{Digest, Sha256};

use crate::check::{NEAR_DUPLICATE_THRESHOLD, PilotKind, PilotRow, core_rows, format_failures, jaccard, parse_pilot_rows, trigrams};

const GENERATED_NOTICE_HEADING: &str = "Generated Japanese text";
const GENERATED_NOTICE: &str = "Generated Japanese text\n=======================\n\nThe generated Japanese sentences, phrases and passages (`ja_gen_*.tsv.gz`) were written for this project with an LLM (Anthropic Claude) from the settings in `gen_settings.tsv.gz`, reviewed by automatic checks and a manual sample, and use the same license as the repository.\n";
const GENERATED_FILTERS: [(&str, &str); 3] = [
    (
        "ja_gen_sentences",
        "LLM-authored; generated-sentence format; exact text duplicates and character 3-gram Jaccard matches of 0.5 or more against bundled core and earlier accepted generated sentences removed; reviewed automatically and by manual sample",
    ),
    (
        "ja_gen_phrases",
        "LLM-authored; Japanese phrase format; exact surface or reading duplicates and character 3-gram Jaccard matches of 0.5 or more against bundled core and earlier accepted generated phrases removed; reviewed automatically and by manual sample",
    ),
    (
        "ja_gen_passages",
        "LLM-authored; generated-passage format; exact bundled text duplicates and character 3-gram Jaccard matches of 0.5 or more against earlier accepted generated passages removed; reviewed automatically and by manual sample",
    ),
];

type Trigrams = Vec<[char; 3]>;
type AcceptedTrigrams = BTreeMap<PilotKind, Vec<(String, Trigrams)>>;

#[derive(Clone, Debug)]
pub struct BundleGeneratedOptions {
    /// Directory containing `bundle.toml`, `reading_overrides.tsv`, and the
    /// listed batch directories.
    pub generated: PathBuf,
    /// Bundled data directory read and updated by this mode.
    pub out: PathBuf,
    /// Directory receiving `bundle_excluded.tsv`.
    pub report_out: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct BundleGeneratedReport {
    pub sentences: usize,
    pub phrases: usize,
    pub passages: usize,
    pub settings: usize,
    pub excluded: usize,
    pub excluded_by_reason: BTreeMap<String, usize>,
    pub excluded_path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Setting {
    id: String,
    genre: String,
    genre_en: String,
    register: String,
    narrator: String,
    scene: String,
    topic: String,
}

#[derive(Clone, Debug)]
struct Candidate {
    row: PilotRow,
    order: usize,
}

#[derive(Clone, Debug)]
struct Accepted {
    kind: PilotKind,
    text: String,
    reading: String,
    setting_id: String,
}

#[derive(Clone, Debug)]
struct Excluded {
    kind: PilotKind,
    setting_id: String,
    text: String,
    reason: String,
}

#[derive(Clone, Debug)]
struct ManifestEntry {
    path: String,
    count: Option<usize>,
    sha256: String,
}

pub fn bundle_generated(options: &BundleGeneratedOptions) -> Result<BundleGeneratedReport> {
    ensure!(
        options.out.join("manifest.toml").exists(),
        "missing {}",
        options.out.join("manifest.toml").display()
    );
    ensure!(options.out.join("NOTICE").exists(), "missing {}", options.out.join("NOTICE").display());
    let batches_path = options.generated.join("bundle.toml");
    let overrides_path = options.generated.join("reading_overrides.tsv");
    let batches = parse_batches(&fs::read_to_string(&batches_path).with_context(|| format!("failed to read {}", batches_path.display()))?)?;
    let overrides = parse_overrides(&fs::read_to_string(&overrides_path).with_context(|| format!("failed to read {}", overrides_path.display()))?)?;

    let mut settings = BTreeMap::new();
    let mut candidates = Vec::new();
    let mut input_paths = vec![batches_path, overrides_path];
    let mut order = 0;
    for batch_name in &batches {
        let batch = options.generated.join(batch_name);
        let settings_path = batch.join("settings.tsv");
        merge_settings(
            &mut settings,
            &parse_settings(&fs::read_to_string(&settings_path).with_context(|| format!("failed to read {}", settings_path.display()))?)?,
        )?;
        input_paths.push(settings_path);
        for kind in PilotKind::ALL {
            let path = batch.join(kind.file_name());
            let source = fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
            for row in parse_pilot_rows(kind, &source) {
                candidates.push(Candidate { row, order });
                order += 1;
            }
            input_paths.push(path);
        }
    }
    candidates.sort_by(|left, right| left.row.setting_id.cmp(&right.row.setting_id).then(left.order.cmp(&right.order)));

    let existing_sentences = read_gzip(&options.out.join("ja_sentences.tsv.gz"))?;
    let existing_phrases = read_gzip(&options.out.join("ja_phrases.tsv.gz"))?;
    let existing_passages = read_gzip(&options.out.join("ja_passages.tsv.gz"))?;
    let sentence_core = core_rows(&existing_sentences);
    let phrase_core = core_rows(&existing_phrases);
    let existing_sentence_texts = first_fields(&existing_sentences, 0);
    let existing_phrase_surfaces = first_fields(&existing_phrases, 0);
    let existing_phrase_readings = first_fields(&existing_phrases, 1);
    let existing_passage_texts = first_fields(&existing_passages, 0);

    let sentence_core_grams = sentence_core
        .iter()
        .map(|row| (row.text.as_str(), trigrams(&row.text)))
        .collect::<Vec<_>>();
    let phrase_core_grams = phrase_core.iter().map(|row| (row.text.as_str(), trigrams(&row.text))).collect::<Vec<_>>();
    let mut accepted = Vec::new();
    let mut excluded = Vec::new();
    let mut accepted_texts: BTreeMap<PilotKind, BTreeSet<String>> = BTreeMap::new();
    let mut accepted_phrase_readings = BTreeSet::new();
    let mut accepted_grams = AcceptedTrigrams::new();

    for candidate in candidates {
        let mut row = candidate.row;
        let override_value = overrides.get(&(row.kind, row.text.clone()));
        if override_value.is_some_and(Option::is_none) {
            excluded.push(exclusion(&row, "override-excluded"));
            continue;
        }
        if let Some(Some(reading)) = override_value {
            row.reading.clone_from(reading);
        }
        let failures = format_failures(&row);
        if !failures.is_empty() {
            excluded.push(exclusion(
                &row,
                &format!(
                    "format:{}",
                    failures.iter().map(|failure| failure.detail.as_str()).collect::<Vec<_>>().join("|")
                ),
            ));
            continue;
        }
        ensure!(
            settings.contains_key(&row.setting_id),
            "{} references unknown setting_id {}",
            row.kind.file_name(),
            row.setting_id
        );

        let exact_reason = match row.kind {
            PilotKind::Sentence => (existing_sentence_texts.contains(&row.text)
                || accepted_texts.get(&row.kind).is_some_and(|texts| texts.contains(&row.text)))
            .then_some("exact-duplicate:text"),
            PilotKind::Passage => (existing_passage_texts.contains(&row.text)
                || accepted_texts.get(&row.kind).is_some_and(|texts| texts.contains(&row.text)))
            .then_some("exact-duplicate:text"),
            PilotKind::Phrase => {
                if existing_phrase_surfaces.contains(&row.text) || accepted_texts.get(&row.kind).is_some_and(|texts| texts.contains(&row.text)) {
                    Some("exact-duplicate:surface")
                } else if existing_phrase_readings.contains(&row.reading) || accepted_phrase_readings.contains(&row.reading) {
                    Some("exact-duplicate:reading")
                } else {
                    None
                }
            }
        };
        if let Some(reason) = exact_reason {
            excluded.push(exclusion(&row, reason));
            continue;
        }

        let grams = trigrams(&row.text);
        let core_partner = match row.kind {
            PilotKind::Sentence => near_partner(&grams, &sentence_core_grams),
            PilotKind::Phrase => near_partner(&grams, &phrase_core_grams),
            PilotKind::Passage => None,
        };
        let generated_partner = accepted_grams.get(&row.kind).and_then(|prior| near_partner_owned(&grams, prior));
        if let Some(partner) = core_partner.or(generated_partner) {
            excluded.push(exclusion(&row, &format!("near-duplicate:{}", clean_field(partner))));
            continue;
        }

        accepted_texts.entry(row.kind).or_default().insert(row.text.clone());
        if row.kind == PilotKind::Phrase {
            accepted_phrase_readings.insert(row.reading.clone());
        }
        accepted_grams.entry(row.kind).or_default().push((row.text.clone(), grams));
        accepted.push(Accepted {
            kind: row.kind,
            text: row.text,
            reading: row.reading,
            setting_id: row.setting_id,
        });
    }

    let used_settings = accepted.iter().map(|row| row.setting_id.as_str()).collect::<BTreeSet<_>>();
    let rendered_settings = settings
        .values()
        .filter(|setting| used_settings.contains(setting.id.as_str()))
        .map(|setting| {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                setting.id, setting.genre, setting.genre_en, setting.register, setting.narrator, setting.scene, setting.topic
            )
        })
        .collect::<String>();
    let render_kind = |kind| {
        accepted
            .iter()
            .filter(|row| row.kind == kind)
            .map(|row| format!("{}\t{}\t{}\tcore\n", row.text, row.reading, row.setting_id))
            .collect::<String>()
    };
    let rendered = [
        ("ja_gen_sentences.tsv.gz", render_kind(PilotKind::Sentence)),
        ("ja_gen_phrases.tsv.gz", render_kind(PilotKind::Phrase)),
        ("ja_gen_passages.tsv.gz", render_kind(PilotKind::Passage)),
        ("gen_settings.tsv.gz", rendered_settings),
    ];
    let mut output_entries = Vec::new();
    for (name, text) in &rendered {
        let bytes = gzip(text.as_bytes())?;
        write_bytes_if_changed(&options.out.join(name), &bytes)?;
        output_entries.push(ManifestEntry {
            path: (*name).to_owned(),
            count: Some(text.lines().count()),
            sha256: sha256_bytes(&bytes),
        });
    }

    fs::create_dir_all(&options.report_out)?;
    let excluded_path = options.report_out.join("bundle_excluded.tsv");
    let excluded_tsv = render_excluded(&excluded);
    write_bytes_if_changed(&excluded_path, excluded_tsv.as_bytes())?;

    let notice_path = options.out.join("NOTICE");
    let notice = update_generated_notice(&fs::read_to_string(&notice_path)?)?;
    write_bytes_if_changed(&notice_path, notice.as_bytes())?;
    let notice_hash = sha256_file(&notice_path)?;

    input_paths.sort();
    let input_entries = input_paths
        .iter()
        .map(|path| {
            Ok(ManifestEntry {
                path: generated_manifest_path(&options.generated, path)?,
                count: None,
                sha256: sha256_file(path)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let manifest_path = options.out.join("manifest.toml");
    let manifest = update_generated_manifest(&fs::read_to_string(&manifest_path)?, &input_entries, &output_entries, &notice_hash)?;
    write_bytes_if_changed(&manifest_path, manifest.as_bytes())?;

    let mut excluded_by_reason = BTreeMap::new();
    for row in &excluded {
        *excluded_by_reason.entry(reason_category(&row.reason).to_owned()).or_insert(0) += 1;
    }
    Ok(BundleGeneratedReport {
        sentences: accepted.iter().filter(|row| row.kind == PilotKind::Sentence).count(),
        phrases: accepted.iter().filter(|row| row.kind == PilotKind::Phrase).count(),
        passages: accepted.iter().filter(|row| row.kind == PilotKind::Passage).count(),
        settings: used_settings.len(),
        excluded: excluded.len(),
        excluded_by_reason,
        excluded_path,
    })
}

fn exclusion(row: &PilotRow, reason: &str) -> Excluded {
    Excluded {
        kind: row.kind,
        setting_id: row.setting_id.clone(),
        text: row.text.clone(),
        reason: reason.to_owned(),
    }
}

fn near_partner<'a>(grams: &[[char; 3]], references: &'a [(&str, Trigrams)]) -> Option<&'a str> {
    references
        .iter()
        .find(|(_, other)| jaccard(grams, other) >= NEAR_DUPLICATE_THRESHOLD)
        .map(|(text, _)| *text)
}

fn near_partner_owned<'a>(grams: &[[char; 3]], references: &'a [(String, Trigrams)]) -> Option<&'a str> {
    references
        .iter()
        .find(|(_, other)| jaccard(grams, other) >= NEAR_DUPLICATE_THRESHOLD)
        .map(|(text, _)| text.as_str())
}

fn first_fields(source: &str, index: usize) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|line| line.split('\t').nth(index))
        .filter(|field| !field.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_batches(source: &str) -> Result<Vec<String>> {
    let line = source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .context("bundle.toml has no batches entry")?;
    let value = line
        .strip_prefix("batches")
        .and_then(|rest| rest.trim_start().strip_prefix('='))
        .map(str::trim);
    let value = value.context("bundle.toml needs batches = [...] ")?;
    let inner = value
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .context("batches must be an array")?;
    let mut batches = Vec::new();
    for item in inner.split(',').map(str::trim).filter(|item| !item.is_empty()) {
        let name = item
            .strip_prefix('"')
            .and_then(|item| item.strip_suffix('"'))
            .context("batch names must be quoted")?;
        ensure!(!name.is_empty() && !name.contains(['/', '\\']), "invalid batch name {name:?}");
        batches.push(name.to_owned());
    }
    ensure!(!batches.is_empty(), "bundle.toml lists no batches");
    ensure!(
        batches.iter().collect::<BTreeSet<_>>().len() == batches.len(),
        "bundle.toml contains duplicate batches"
    );
    Ok(batches)
}

fn parse_overrides(source: &str) -> Result<BTreeMap<(PilotKind, String), Option<String>>> {
    let mut lines = source.lines();
    ensure!(lines.next() == Some("kind\ttext\treading"), "reading_overrides.tsv has an invalid header");
    let mut overrides = BTreeMap::new();
    for (index, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 3, "reading_overrides.tsv line {} needs three fields", index + 2);
        let kind = parse_kind(fields[0]).with_context(|| format!("reading_overrides.tsv line {}", index + 2))?;
        let value = (fields[2] != "-").then(|| fields[2].to_owned());
        ensure!(
            overrides.insert((kind, fields[1].to_owned()), value).is_none(),
            "reading_overrides.tsv line {} duplicates an override",
            index + 2
        );
    }
    Ok(overrides)
}

fn parse_kind(value: &str) -> Result<PilotKind> {
    match value {
        "sentence" => Ok(PilotKind::Sentence),
        "phrase" => Ok(PilotKind::Phrase),
        "passage" => Ok(PilotKind::Passage),
        _ => bail!("unknown kind {value:?}"),
    }
}

fn parse_settings(source: &str) -> Result<Vec<Setting>> {
    let mut lines = source.lines();
    ensure!(
        lines.next() == Some("setting_id\tgenre\tregister\tnarrator\tscene\ttopic\tprompt"),
        "settings.tsv has an invalid header"
    );
    let mut settings = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        ensure!(fields.len() == 7, "settings.tsv line {} needs seven fields", index + 2);
        settings.push(Setting {
            id: fields[0].to_owned(),
            genre: fields[1].to_owned(),
            genre_en: genre_en(fields[1])?.to_owned(),
            register: fields[2].to_owned(),
            narrator: fields[3].to_owned(),
            scene: fields[4].to_owned(),
            topic: fields[5].to_owned(),
        });
    }
    Ok(settings)
}

fn genre_en(genre: &str) -> Result<&'static str> {
    match genre {
        "小説（一人称）" => Ok("Novel (first person)"),
        "小説（三人称）" => Ok("Novel (third person)"),
        "会話の多い小説" => Ok("Dialogue-heavy novel"),
        "随筆" => Ok("Essay"),
        "評論" => Ok("Critical essay"),
        "紀行" => Ok("Travelogue"),
        "書簡" => Ok("Letter"),
        "説明文" => Ok("Expository text"),
        "日記" => Ok("Diary"),
        _ => bail!("genre has no English mapping: {genre}"),
    }
}

fn merge_settings(all: &mut BTreeMap<String, Setting>, settings: &[Setting]) -> Result<()> {
    for setting in settings {
        if let Some(previous) = all.insert(setting.id.clone(), setting.clone()) {
            ensure!(previous == *setting, "setting_id {} has conflicting definitions", setting.id);
        }
    }
    Ok(())
}

fn render_excluded(rows: &[Excluded]) -> String {
    let mut output = String::from("kind\tsetting_id\ttext\treason\n");
    for row in rows {
        output.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            kind_name(row.kind),
            clean_field(&row.setting_id),
            clean_field(&row.text),
            clean_field(&row.reason)
        ));
    }
    output
}

fn kind_name(kind: PilotKind) -> &'static str {
    match kind {
        PilotKind::Sentence => "sentence",
        PilotKind::Phrase => "phrase",
        PilotKind::Passage => "passage",
    }
}

fn clean_field(value: &str) -> String {
    value.replace(['\t', '\r', '\n'], " ")
}

fn reason_category(reason: &str) -> &str {
    reason.split_once(':').map_or(reason, |(category, _)| category)
}

fn generated_manifest_path(root: &Path, path: &Path) -> Result<String> {
    let relative = path
        .strip_prefix(root)
        .with_context(|| format!("{} is outside {}", path.display(), root.display()))?;
    Ok(format!("generated/{}", relative.to_string_lossy()))
}

fn update_generated_notice(source: &str) -> Result<String> {
    let mut base = source.to_owned();
    let section_with_separator = format!("\n\n{GENERATED_NOTICE}");
    if let Some(index) = base.find(&section_with_separator) {
        base.replace_range(index..index + section_with_separator.len(), "");
    } else if base.starts_with(GENERATED_NOTICE) {
        base.replace_range(..GENERATED_NOTICE.len(), "");
    } else {
        ensure!(
            !base.contains(GENERATED_NOTICE_HEADING),
            "the existing generated Japanese text NOTICE section has unexpected content"
        );
    }
    let mut output = base.trim_end_matches('\n').to_owned();
    if !output.is_empty() {
        output.push_str("\n\n");
    }
    output.push_str(GENERATED_NOTICE);
    Ok(output)
}

fn update_generated_manifest(source: &str, inputs: &[ManifestEntry], outputs: &[ManifestEntry], notice_hash: &str) -> Result<String> {
    let generated_input_paths = inputs.iter().map(|entry| entry.path.as_str()).collect::<BTreeSet<_>>();
    let generated_output_paths = outputs.iter().map(|entry| entry.path.as_str()).collect::<BTreeSet<_>>();
    let mut blocks = Vec::new();
    for block in source.trim_end_matches('\n').split("\n\n") {
        if block.starts_with("[filters]") {
            let mut lines = block
                .lines()
                .filter(|line| !GENERATED_FILTERS.iter().any(|(key, _)| line.starts_with(&format!("{key} = "))))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            for (key, value) in GENERATED_FILTERS {
                lines.push(format!("{key} = \"{}\"", toml_escape(value)));
            }
            blocks.push(lines.join("\n"));
            continue;
        }
        if block.starts_with("[[inputs]]") && block_path(block).is_some_and(|path| generated_input_paths.contains(path)) {
            continue;
        }
        if block.starts_with("[[outputs]]") {
            if block_path(block).is_some_and(|path| generated_output_paths.contains(path)) {
                continue;
            }
            if block_path(block) == Some("NOTICE") {
                blocks.push(replace_sha256(block, notice_hash));
                continue;
            }
        }
        blocks.push(block.to_owned());
    }
    let input_position = blocks.iter().position(|block| block.starts_with("[[outputs]]")).unwrap_or(blocks.len());
    for (offset, entry) in inputs.iter().enumerate() {
        blocks.insert(input_position + offset, render_manifest_entry("inputs", entry));
    }
    let output_position = blocks.len();
    for (offset, entry) in outputs.iter().enumerate() {
        blocks.insert(output_position + offset, render_manifest_entry("outputs", entry));
    }
    let mut output = blocks.join("\n\n");
    output.push('\n');
    Ok(output)
}

fn block_path(block: &str) -> Option<&str> {
    block
        .lines()
        .find_map(|line| line.strip_prefix("path = \"").and_then(|path| path.strip_suffix('"')))
}

fn replace_sha256(block: &str, hash: &str) -> String {
    block
        .lines()
        .map(|line| {
            if line.starts_with("sha256 = ") {
                format!("sha256 = \"{hash}\"")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_manifest_entry(kind: &str, entry: &ManifestEntry) -> String {
    let mut block = format!("[[{kind}]]\npath = \"{}\"\n", toml_escape(&entry.path));
    if let Some(count) = entry.count {
        block.push_str(&format!("count = {count}\n"));
    }
    block.push_str(&format!("sha256 = \"{}\"", entry.sha256));
    block
}

fn toml_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn read_gzip(path: &Path) -> Result<String> {
    let mut content = String::new();
    GzDecoder::new(File::open(path).with_context(|| format!("failed to open {}", path.display()))?)
        .read_to_string(&mut content)
        .with_context(|| format!("failed to read {}", path.display()))?;
    Ok(content)
}

fn gzip(content: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzBuilder::new().mtime(0).write(Vec::new(), Compression::best());
    encoder.write_all(content)?;
    Ok(encoder.finish()?)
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
