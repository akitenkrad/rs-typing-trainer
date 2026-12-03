use rs_typing_trainer::config::DataConfig;
use rs_typing_trainer::data::{DataCatalog, DataKind, PromptSource, Tier, TrainingDataSource};
use rs_typing_trainer::engine::judge::{Judge, JudgeResult};
use rs_typing_trainer::engine::romaji::RomajiJudge;
use rs_typing_trainer::ui::bigtext::{BigTextSize, font};
use tempfile::TempDir;

const BLOCKLIST_EN: &str = include_str!("../../tools/gen-data/blocklist_en.txt");
const MANIFEST: &str = include_str!("../../data/manifest.toml");
const SENTENCES_JA_GZ: &[u8] = include_bytes!("../../data/ja_sentences.tsv.gz");
const PHRASES_JA_GZ: &[u8] = include_bytes!("../../data/ja_phrases.tsv.gz");
const PASSAGES_JA_GZ: &[u8] = include_bytes!("../../data/ja_passages.tsv.gz");
const AOZORA_WORKS_GZ: &[u8] = include_bytes!("../../data/aozora_works.tsv.gz");
const GEN_SENTENCES_JA_GZ: &[u8] = include_bytes!("../../data/ja_gen_sentences.tsv.gz");
const GEN_PHRASES_JA_GZ: &[u8] = include_bytes!("../../data/ja_gen_phrases.tsv.gz");
const GEN_PASSAGES_JA_GZ: &[u8] = include_bytes!("../../data/ja_gen_passages.tsv.gz");
const GEN_SETTINGS_GZ: &[u8] = include_bytes!("../../data/gen_settings.tsv.gz");

fn gunzip_text(bytes: &[u8]) -> String {
    let mut text = String::new();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(bytes), &mut text).unwrap();
    text
}

fn manifest_sha256(path: &str) -> String {
    let manifest = MANIFEST.parse::<toml::Value>().unwrap();
    manifest["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|output| output["path"].as_str() == Some(path))
        .and_then(|output| output["sha256"].as_str())
        .unwrap()
        .to_owned()
}

fn manifest_count(path: &str) -> usize {
    let manifest = MANIFEST.parse::<toml::Value>().unwrap();
    manifest["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|output| output["path"].as_str() == Some(path))
        .and_then(|output| output["count"].as_integer())
        .and_then(|count| usize::try_from(count).ok())
        .unwrap()
}

fn guide_is_accepted(reading: &str) -> bool {
    let mut judge = RomajiJudge::new(reading);
    let guide = judge.guide().to_owned();
    let mut complete = false;
    for character in guide.chars() {
        match judge.input(&character.to_string()) {
            JudgeResult::Mistype => return false,
            JudgeResult::ItemCompleted => complete = true,
            JudgeResult::Correct => {}
        }
    }
    complete
}

#[test]
fn bundled_data_has_expected_counts_and_romaji_coverage() {
    let home = TempDir::new().unwrap();
    let catalog = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();

    assert!(catalog.words_en().len() >= 20_000);
    assert!(catalog.words_ja().len() >= 10_000);
    assert!(catalog.sentences_en().len() >= 15_000);
    assert!(catalog.sentences_ja().len() >= 3_000);
    for kind in [
        DataKind::EnglishWord,
        DataKind::JapaneseWord,
        DataKind::EnglishSentence,
        DataKind::JapaneseSentence,
    ] {
        let rows = catalog.fixed_items(kind);
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| matches!(row.tier, Tier::Core | Tier::Ext)));
        assert!(rows.iter().any(|row| row.tier == Tier::Core));
        assert!(rows.iter().any(|row| row.tier == Tier::Ext));
    }

    let allowed_reading = |reading: &str| {
        reading
            .chars()
            .all(|character| matches!(character, '\u{3041}'..='\u{3096}' | 'ー' | '、' | '。' | '「' | '」'))
    };
    assert!(catalog.words_ja().iter().all(|row| allowed_reading(&row.reading)));
    assert!(catalog.sentences_ja().iter().all(|row| allowed_reading(&row.reading)));
    for row in catalog.words_ja() {
        assert!(guide_is_accepted(&row.reading), "untypable word: {}\t{}", row.text, row.reading);
    }
    for row in catalog.sentences_ja() {
        assert!(guide_is_accepted(&row.reading), "untypable sentence: {}\t{}", row.text, row.reading);
    }
}

#[test]
fn bundled_phrases_match_the_manifest_and_input_contracts() {
    let home = TempDir::new().unwrap();
    let catalog = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();
    let english = catalog.fixed_items(DataKind::EnglishPhrase);
    let japanese = catalog.fixed_items(DataKind::JapanesePhrase);

    assert_eq!(english.len(), manifest_count("en_phrases.tsv.gz"));
    assert_eq!(
        japanese.len(),
        manifest_count("ja_phrases.tsv.gz") + manifest_count("ja_gen_phrases.tsv.gz")
    );
    for row in english {
        let length = row.text.chars().count();
        assert!((10..=29).contains(&length), "English phrase has {length} characters: {}", row.text);
        assert!(
            row.text.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
            "English phrase is not printable ASCII: {}",
            row.text
        );
    }
    for row in japanese {
        let reading = row.reading.as_deref().unwrap();
        let length = reading.chars().count();
        assert!(
            (6..=20).contains(&length),
            "Japanese phrase reading has {length} characters: {}\t{reading}",
            row.text
        );
        assert!(guide_is_accepted(reading), "untypable Japanese phrase: {}\t{reading}", row.text);
        assert_eq!(row.tier, Tier::Core);
    }
}

#[test]
fn generated_japanese_data_meets_the_bundled_contract() {
    let settings = gunzip_text(GEN_SETTINGS_GZ);
    let setting_ids = settings
        .lines()
        .map(|line| {
            let fields = line.split('\t').collect::<Vec<_>>();
            assert_eq!(fields.len(), 7, "generated setting needs seven fields: {line}");
            assert!(!fields[1].is_empty() && !fields[2].is_empty());
            fields[0].to_owned()
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(setting_ids.len(), manifest_count("gen_settings.tsv.gz"));

    let existing_sentences = gunzip_text(SENTENCES_JA_GZ)
        .lines()
        .map(|line| line.split('\t').next().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    let existing_phrases = gunzip_text(PHRASES_JA_GZ)
        .lines()
        .map(|line| line.split('\t').next().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    let existing_phrase_readings = gunzip_text(PHRASES_JA_GZ)
        .lines()
        .map(|line| line.split('\t').nth(1).unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    let existing_passages = gunzip_text(PASSAGES_JA_GZ)
        .lines()
        .map(|line| line.split('\t').next().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    let allowed_sentence_reading = |reading: &str| {
        reading
            .chars()
            .all(|character| matches!(character, '\u{3041}'..='\u{3096}' | 'ー' | '、' | '。' | '「' | '」'))
    };
    for (name, bytes, existing, phrase) in [
        ("ja_gen_sentences.tsv.gz", GEN_SENTENCES_JA_GZ, &existing_sentences, false),
        ("ja_gen_phrases.tsv.gz", GEN_PHRASES_JA_GZ, &existing_phrases, true),
        ("ja_gen_passages.tsv.gz", GEN_PASSAGES_JA_GZ, &existing_passages, false),
    ] {
        let text = gunzip_text(bytes);
        assert_eq!(text.lines().count(), manifest_count(name));
        let digest = rs_typing_trainer::bench::sha256_digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(digest, manifest_sha256(name));
        let mut seen_texts = BTreeSet::new();
        let mut seen_readings = BTreeSet::new();
        for line in text.lines() {
            let fields = line.split('\t').collect::<Vec<_>>();
            assert_eq!(fields.len(), 4, "generated row needs four fields: {line}");
            let (surface, reading, setting_id, tier) = (fields[0], fields[1], fields[2], fields[3]);
            assert_eq!(tier, "core", "{line}");
            assert!(setting_ids.contains(setting_id), "unknown setting {setting_id}: {line}");
            assert!(!existing.contains(surface), "generated row duplicates existing text: {surface}");
            assert!(seen_texts.insert(surface), "duplicate generated text: {surface}");
            assert!(seen_readings.insert(reading), "duplicate generated reading: {reading}");
            assert_eq!(surface.matches('ー').count(), reading.matches('ー').count(), "{line}");
            if phrase {
                assert!(
                    !existing_phrase_readings.contains(reading),
                    "generated phrase duplicates existing reading: {reading}"
                );
                assert!(
                    reading
                        .chars()
                        .all(|character| matches!(character, '\u{3041}'..='\u{3096}' | 'ー' | '！' | '？')),
                    "{line}"
                );
            } else {
                assert!(allowed_sentence_reading(reading), "{line}");
            }
            assert!(guide_is_accepted(reading), "untypable generated row: {line}");
        }
    }
}

#[test]
fn generated_rows_follow_existing_rows_and_phrase_ranks_continue() {
    let home = TempDir::new().unwrap();
    let catalog = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();
    let existing_sentence_count = manifest_count("ja_sentences.tsv.gz");
    let existing_phrase_count = manifest_count("ja_phrases.tsv.gz");
    let existing_passage_count = manifest_count("ja_passages.tsv.gz");

    let sentences = catalog.fixed_items(DataKind::JapaneseSentence);
    assert_eq!(sentences.len(), existing_sentence_count + manifest_count("ja_gen_sentences.tsv.gz"));
    assert!(
        sentences[..existing_sentence_count]
            .iter()
            .all(|row| row.source_id.as_deref() != Some("G021"))
    );
    assert_eq!(sentences[existing_sentence_count].source_id.as_deref(), Some("G021"));
    assert!(sentences[existing_sentence_count..].iter().all(|row| row.tier == Tier::Core));

    let phrases = catalog.fixed_items(DataKind::JapanesePhrase);
    assert_eq!(phrases.len(), existing_phrase_count + manifest_count("ja_gen_phrases.tsv.gz"));
    let maximum_existing_rank = phrases[..existing_phrase_count].iter().filter_map(|row| row.rank).max().unwrap();
    for (offset, row) in phrases[existing_phrase_count..].iter().enumerate() {
        assert_eq!(row.rank, Some(maximum_existing_rank + offset + 1));
        assert_eq!(row.tier, Tier::Core);
    }

    assert_eq!(
        catalog.passages_ja().len(),
        existing_passage_count + manifest_count("ja_gen_passages.tsv.gz")
    );
    assert!(
        catalog.passages_ja()[..existing_passage_count]
            .iter()
            .all(|row| matches!(row.source, Some(PromptSource::Aozora { .. })))
    );
    assert!(
        catalog.passages_ja()[existing_passage_count..]
            .iter()
            .all(|row| matches!(row.source, Some(PromptSource::Generated { .. })))
    );
}

#[test]
fn bundled_tsv_rows_have_the_documented_shapes_and_no_blocklisted_words() {
    let home = TempDir::new().unwrap();
    let catalog = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();

    let blocklist = BLOCKLIST_EN.lines().filter(|line| !line.is_empty()).collect::<BTreeSet<_>>();
    assert!(catalog.words_en().iter().all(|word| !blocklist.contains(word.as_str())));
}

#[test]
fn bundled_english_sentences_have_no_complete_dialogue_quote_sequences() {
    fn is_complete_dialogue_quote_sequence(text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut cursor = 0;
        if bytes.first() != Some(&b'"') {
            return false;
        }
        loop {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor] != b'"' {
                cursor += 1;
            }
            if cursor == bytes.len() {
                return false;
            }
            cursor += 1;
            if cursor == bytes.len() {
                return true;
            }
            if bytes[cursor] != b' ' {
                return false;
            }
            while cursor < bytes.len() && bytes[cursor] == b' ' {
                cursor += 1;
            }
            if cursor == bytes.len() || bytes[cursor] != b'"' {
                return false;
            }
        }
    }

    let home = TempDir::new().unwrap();
    let catalog = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();

    let quoted = catalog
        .sentences_en()
        .iter()
        .filter(|text| is_complete_dialogue_quote_sequence(text))
        .collect::<Vec<_>>();
    assert!(
        quoted.is_empty(),
        "complete dialogue quote sequences remain: {:?}",
        &quoted[..quoted.len().min(3)]
    );
}

#[test]
fn bundled_japanese_readings_only_keep_written_long_vowel_marks() {
    let home = TempDir::new().unwrap();
    let catalog = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();
    for row in catalog.sentences_ja() {
        let text = &row.text;
        let reading = &row.reading;
        assert_eq!(
            reading.matches('ー').count(),
            text.matches('ー').count(),
            "sentence reading introduced or removed a long-vowel mark: {text}\t{reading}"
        );
    }

    for row in catalog.words_ja() {
        let surface = &row.text;
        let reading = &row.reading;
        assert!(
            !reading.contains('ー') || surface.contains('ー'),
            "word reading introduced a long-vowel mark: {surface}\t{reading}"
        );
    }
}

#[test]
fn public_docs_and_bundled_data_do_not_name_the_english_distributor() {
    fn collect(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        if path.is_file() {
            files.push(path.to_owned());
        } else {
            for entry in std::fs::read_dir(path).unwrap() {
                collect(&entry.unwrap().path(), files);
            }
        }
    }
    let mut files = vec!["README.md".into(), "README.ja.md".into()];
    collect(std::path::Path::new("data"), &mut files);
    collect(std::path::Path::new("docs"), &mut files);
    for path in files {
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).to_ascii_lowercase();
        assert!(!text.contains("gutenberg"), "forbidden name in {}", path.display());
    }
}

#[test]
fn bundled_fonts_have_the_expected_character_sets_and_japanese_coverage() {
    let dot12 = font(BigTextSize::Dot12).unwrap();
    let dot16 = font(BigTextSize::Dot16).unwrap();
    for bundled in [dot12, dot16] {
        assert_eq!(bundled.fullwidth_glyph_count(), 6_879);
        assert_eq!(bundled.halfwidth_glyph_count(), 95 + 63);
        assert!((0x20_u32..=0x7e).all(|codepoint| bundled.contains(char::from_u32(codepoint).unwrap())));
        assert!((0xff61_u32..=0xff9f).all(|codepoint| bundled.contains(char::from_u32(codepoint).unwrap())));
    }

    let home = TempDir::new().unwrap();
    let catalog = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();
    let coverage = |texts: Vec<&str>| {
        let characters = texts.into_iter().flat_map(str::chars).collect::<BTreeSet<_>>();
        let covered = characters.iter().filter(|character| dot12.contains(**character)).count();
        (covered, characters.len(), covered as f64 * 100.0 / characters.len() as f64)
    };
    let words = coverage(catalog.words_ja().iter().map(|row| row.text.as_str()).collect());
    let sentences = coverage(catalog.sentences_ja().iter().map(|row| row.text.as_str()).collect());
    eprintln!(
        "Shinonome coverage: Japanese words {}/{} ({:.3}%), Japanese sentences {}/{} ({:.3}%)",
        words.0, words.1, words.2, sentences.0, sentences.1, sentences.2
    );
    assert!(words.2 >= 95.0, "word coverage is only {:.3}%", words.2);
    assert!(sentences.2 >= 95.0, "sentence coverage is only {:.3}%", sentences.2);
}

#[test]
fn bundled_passages_match_the_manifest_and_cite_listed_works() {
    let digest = rs_typing_trainer::bench::sha256_digest(PASSAGES_JA_GZ)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(digest, manifest_sha256("ja_passages.tsv.gz"));

    let works = gunzip_text(AOZORA_WORKS_GZ)
        .lines()
        .filter_map(|line| line.split('\t').next().map(str::to_owned))
        .collect::<BTreeSet<_>>();
    let passages = gunzip_text(PASSAGES_JA_GZ);
    let rows = passages.lines().filter(|line| !line.is_empty()).collect::<Vec<_>>();
    assert_eq!(rows.len(), manifest_count("ja_passages.tsv.gz"));
    assert!(!rows.is_empty());

    let mut texts = BTreeSet::new();
    for row in rows {
        let fields = row.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 5, "passage row needs five fields: {row}");
        let (text, reading, source_id, tier) = (fields[0], fields[1], fields[2], fields[4]);
        assert!(
            works.contains(source_id),
            "passage cites a work missing from aozora_works.tsv.gz: {source_id}"
        );
        assert_eq!(tier, "ext", "{row}");
        assert!(texts.insert(text), "duplicate passage: {text}");
        assert!(text.ends_with('。'), "{text}");
        assert!(text.matches('。').count() >= 3, "a passage has at least three sentences: {text}");
        assert!(text.chars().count() <= 160, "passage is too long: {text}");
        assert!(
            reading
                .chars()
                .all(|character| matches!(character, '\u{3041}'..='\u{3096}' | 'ー' | '、' | '。' | '「' | '」')),
            "{text}\t{reading}"
        );
        assert_eq!(reading.matches('ー').count(), text.matches('ー').count(), "{text}\t{reading}");
        assert!(guide_is_accepted(reading), "untypable passage: {text}\t{reading}");
    }
}

use std::collections::BTreeSet;
