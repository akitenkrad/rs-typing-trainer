use std::fs;
use std::path::{Path, PathBuf};

use gen_data::{
    CheckOptions, DEFAULT_WATCH_PHRASES, PilotAnalysis, PilotItem, PilotKind, ReadingMatch, StatGroup, WATCH_PHRASES_FILE, check_generated,
    gzip_deterministic, kind_summary,
};
use tempfile::TempDir;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pilot")
}

/// Lays the fixtures out as a generated directory and a bundled data directory.
fn setup() -> (TempDir, CheckOptions) {
    let temp = TempDir::new().unwrap();
    let generated = temp.path().join("generated");
    let data = temp.path().join("data");
    fs::create_dir_all(&generated).unwrap();
    fs::create_dir_all(&data).unwrap();
    for name in ["pilot_sentences.tsv", "pilot_phrases.tsv", "pilot_passages.tsv"] {
        fs::copy(fixtures().join(name), generated.join(name)).unwrap();
    }
    for (source, target) in [("core_sentences.tsv", "ja_sentences.tsv.gz"), ("core_phrases.tsv", "ja_phrases.tsv.gz")] {
        let content = fs::read(fixtures().join(source)).unwrap();
        fs::write(data.join(target), gzip_deterministic(&content).unwrap()).unwrap();
    }
    let options = CheckOptions {
        generated,
        data,
        out: temp.path().join("out"),
    };
    (temp, options)
}

fn analysis(options: &CheckOptions) -> PilotAnalysis {
    let mut inputs = gen_data::PilotInputs {
        watch_phrases: DEFAULT_WATCH_PHRASES.iter().map(|phrase| (*phrase).to_owned()).collect(),
        ..Default::default()
    };
    for kind in PilotKind::ALL {
        let source = fs::read_to_string(options.generated.join(kind.file_name())).unwrap();
        inputs.rows.extend(gen_data::parse_pilot_rows(kind, &source));
    }
    inputs.core_sentences = gen_data::core_rows(&fs::read_to_string(fixtures().join("core_sentences.tsv")).unwrap());
    inputs.core_phrases = gen_data::core_rows(&fs::read_to_string(fixtures().join("core_phrases.tsv")).unwrap());
    gen_data::analyze(&inputs).unwrap()
}

fn item<'a>(analysis: &'a PilotAnalysis, kind: PilotKind, setting_id: &str) -> &'a PilotItem {
    analysis
        .items
        .iter()
        .find(|item| item.row.kind == kind && item.row.setting_id == setting_id)
        .unwrap_or_else(|| panic!("no {kind:?} row for {setting_id}"))
}

fn details(item: &PilotItem) -> Vec<&str> {
    item.failures.iter().map(|failure| failure.detail.as_str()).collect()
}

fn analyze_row(kind: PilotKind, text: &str, reading: &str) -> PilotItem {
    let source = format!("{text}\t{reading}\tLONG_VOWEL\n");
    let inputs = gen_data::PilotInputs {
        rows: gen_data::parse_pilot_rows(kind, &source),
        ..Default::default()
    };
    gen_data::analyze(&inputs).unwrap().items.remove(0)
}

#[test]
fn generated_sentence_accepts_long_vowel_marks_and_matches_ipadic() {
    let item = analyze_row(
        PilotKind::Sentence,
        "朝のコーヒーを飲みながら、今日の予定を確かめた。",
        "あさのこーひーをのみながら、きょうのよていをたしかめた。",
    );

    assert!(item.passed(), "{:?}", details(&item));
    assert_eq!(item.ipadic_reading, "あさのこーひーをのみながら、きょうのよていをたしかめた。");
    assert_eq!(item.reading_match, ReadingMatch::Match);
    assert!(item.reading_diff.is_empty());
}

#[test]
fn generated_passage_accepts_long_vowel_marks_in_each_sentence() {
    let sentence = "朝のコーヒーを飲みながら、今日の予定を確かめた。";
    let reading = "あさのこーひーをのみながら、きょうのよていをたしかめた。";
    let item = analyze_row(PilotKind::Passage, &sentence.repeat(3), &reading.repeat(3));

    assert!(item.passed(), "{:?}", details(&item));
    assert_eq!(item.reading_match, ReadingMatch::Match);
}

#[test]
fn generated_sentence_requires_matching_long_vowel_counts() {
    let item = analyze_row(
        PilotKind::Sentence,
        "朝のコーヒーを飲みながら、今日の予定を確かめた。",
        "あさのこーひいをのみながら、きょうのよていをたしかめた。",
    );

    assert_eq!(details(&item), ["ーの数の不一致(本文2/読み1)"]);
}

#[test]
fn generated_sentence_rejects_nonstandard_long_vowel_lookalikes() {
    for (text, reading, expected) in [
        (
            "朝のコ－ヒーを飲みながら、今日の予定を確かめた。",
            "あさのこひーをのみながら、きょうのよていをたしかめた。",
            "使えない文字(－)",
        ),
        (
            "朝のコ―ヒーを飲みながら、今日の予定を確かめた。",
            "あさのこひーをのみながら、きょうのよていをたしかめた。",
            "使えない文字(―)",
        ),
        (
            "朝のコｰヒーを飲みながら、今日の予定を確かめた。",
            "あさのこひーをのみながら、きょうのよていをたしかめた。",
            "使えない文字(ｰ)",
        ),
    ] {
        let item = analyze_row(PilotKind::Sentence, text, reading);
        assert_eq!(details(&item), [expected]);
    }
}

#[test]
fn sentence_format_failures_name_their_reasons() {
    let (_temp, options) = setup();
    let analysis = analysis(&options);

    assert!(item(&analysis, PilotKind::Sentence, "G001").passed());
    assert_eq!(details(item(&analysis, PilotKind::Sentence, "G004")), ["ーの数の不一致(本文2/読み0)"]);
    assert_eq!(details(item(&analysis, PilotKind::Sentence, "G005")), ["字数(6)"]);
    assert_eq!(details(item(&analysis, PilotKind::Sentence, "G006")), ["鉤括弧の不対応"]);
    let malformed = analysis.items.iter().find(|item| item.row.malformed).unwrap();
    assert_eq!(details(malformed), ["列数"]);
    assert_eq!(malformed.reading_match, ReadingMatch::NotChecked);
}

#[test]
fn phrase_format_uses_the_phrase_conditions_and_uniqueness() {
    let (_temp, options) = setup();
    let analysis = analysis(&options);
    let phrase = |id: &str, surface: &str| {
        analysis
            .items
            .iter()
            .find(|item| item.row.kind == PilotKind::Phrase && item.row.setting_id == id && item.row.text == surface)
            .unwrap()
    };

    assert!(phrase("G001", "冷えたすいか").passed());
    assert_eq!(details(phrase("G002", "短い")), ["読みの字数(4)"]);
    assert_eq!(details(phrase("G003", "遠い山、の音")), ["使えない文字(、)"]);
    assert!(phrase("G003", "小さな庭の花").passed());
    assert_eq!(details(phrase("G004", "小さな庭の花")), ["表記の重複"]);
}

#[test]
fn passage_format_checks_each_sentence_the_length_and_the_sentence_count() {
    let (_temp, options) = setup();
    let analysis = analysis(&options);

    assert!(item(&analysis, PilotKind::Passage, "G001").passed());
    assert!(item(&analysis, PilotKind::Passage, "G003").passed());
    assert_eq!(details(item(&analysis, PilotKind::Passage, "G002")), ["段落の文数(1)", "第1文: 字数(13)"]);
}

#[test]
fn readings_are_compared_with_the_ipadic_sentence_rules() {
    let (_temp, options) = setup();
    let analysis = analysis(&options);

    // The particle は stays as written on both sides.
    let matched = item(&analysis, PilotKind::Sentence, "G002");
    assert_eq!(matched.reading_match, ReadingMatch::Match);
    assert!(matched.reading_diff.is_empty());

    let mismatched = item(&analysis, PilotKind::Sentence, "G003");
    assert_eq!(mismatched.reading_match, ReadingMatch::Mismatch);
    assert_eq!(mismatched.reading_diff, "春風: IPADIC「しゅんぷう」 LLM「はるかぜ」");

    let unreadable = item(&analysis, PilotKind::Sentence, "G008");
    assert_eq!(unreadable.reading_match, ReadingMatch::Unreadable);
    assert!(unreadable.reading_diff.starts_with("読めない語: "), "{}", unreadable.reading_diff);
    assert!(unreadable.ipadic_reading.contains(":*]"));

    let phrase = analysis
        .items
        .iter()
        .find(|item| item.row.kind == PilotKind::Phrase && item.row.text == "赤い屋根の家")
        .unwrap();
    assert_eq!(phrase.reading_match, ReadingMatch::Mismatch);
    assert_eq!(phrase.reading_diff, "家: IPADIC「いえ」 LLM「うち」");

    assert_eq!(item(&analysis, PilotKind::Passage, "G001").reading_match, ReadingMatch::Match);
    let passage = item(&analysis, PilotKind::Passage, "G003");
    assert_eq!(passage.reading_match, ReadingMatch::Mismatch);
    assert_eq!(passage.reading_diff, "私: IPADIC「わたし」 LLM「わたくし」");
}

#[test]
fn near_duplicates_are_found_among_generated_rows_and_against_core_only() {
    let (_temp, options) = setup();
    let analysis = analysis(&options);

    let first = item(&analysis, PilotKind::Sentence, "G001");
    let partners = first
        .near_duplicates
        .iter()
        .map(|duplicate| duplicate.partner.as_str())
        .collect::<Vec<_>>();
    assert!(partners.contains(&"短文:G007:駅の前で古い友人に会って話をしていた。"), "{partners:?}");
    assert!(partners.contains(&"core短文:駅の前で古い友人に会って話をしたのだ。"), "{partners:?}");
    // The ext row of the bundled sentences is not compared.
    assert!(!partners.iter().any(|partner| partner.contains("話をしたよ")), "{partners:?}");
    assert!(item(&analysis, PilotKind::Sentence, "G002").near_duplicates.is_empty());

    assert_eq!(analysis.generated_pairs.get(&(PilotKind::Sentence, PilotKind::Sentence)), Some(&1));
    assert_eq!(analysis.generated_pairs.get(&(PilotKind::Phrase, PilotKind::Phrase)), Some(&1));
    assert_eq!(analysis.core_pairs.get(&PilotKind::Sentence), Some(&2));
    assert_eq!(analysis.core_pairs.get(&PilotKind::Phrase), Some(&1));
}

#[test]
fn summaries_count_per_kind() {
    let (_temp, options) = setup();
    let analysis = analysis(&options);

    let sentences = kind_summary(&analysis, PilotKind::Sentence);
    assert_eq!((sentences.items, sentences.passed), (9, 5));
    assert_eq!((sentences.matched, sentences.mismatched, sentences.unreadable_passed), (3, 1, 1));
    assert_eq!(sentences.unreadable_all, 1);
    assert_eq!(sentences.with_generated_duplicate, 2);
    assert_eq!(sentences.with_core_duplicate, 2);
    assert_eq!(sentences.failure_categories.get("字数"), Some(&1));
    assert_eq!(sentences.failure_categories.get("ーの数の不一致"), Some(&1));
    assert_eq!(sentences.failure_categories.get("列数"), Some(&1));

    let phrases = kind_summary(&analysis, PilotKind::Phrase);
    assert_eq!((phrases.items, phrases.passed, phrases.matched, phrases.mismatched), (7, 4, 3, 1));

    let passages = kind_summary(&analysis, PilotKind::Passage);
    assert_eq!((passages.items, passages.passed, passages.matched, passages.mismatched), (3, 2, 1, 1));
}

#[test]
fn phrasing_and_sound_statistics_are_counted_per_sentence() {
    let (_temp, options) = setup();
    let analysis = analysis(&options);
    let passages = &analysis.stats[&StatGroup::Generated(PilotKind::Passage)];

    // Two three-sentence passages and one single-sentence passage.
    assert_eq!(passages.units, 7);
    assert_eq!(passages.watch.get("ふと"), Some(&1));
    assert_eq!(passages.watch.get("そっと"), Some(&1));
    assert_eq!(passages.adverbs.get("ふと"), Some(&1));
    assert_eq!(passages.adverbs.get("そっと"), Some(&1));
    assert_eq!(passages.units_with_ending, 7);
    assert_eq!(passages.endings.get("い + た"), Some(&2));

    let core = &analysis.stats[&StatGroup::CoreSentences];
    assert_eq!(core.units, 2);
    assert_eq!(core.endings.get("の + だ"), Some(&1));

    // 「こひい…」 has no small kana; 「りょうり」 has one.
    let sentences = &analysis.stats[&StatGroup::Generated(PilotKind::Sentence)];
    assert!(sentences.kanji > 0 && sentences.kanji < sentences.text_chars);
    assert!(passages.youon >= 1);
    assert!(passages.sokuon >= 1);
}

#[test]
fn check_writes_report_and_summary_and_creates_the_watch_list() {
    let (_temp, options) = setup();
    let report = check_generated(&options).unwrap();

    assert!(report.watch_list_created);
    assert_eq!(
        fs::read_to_string(options.generated.join(WATCH_PHRASES_FILE)).unwrap(),
        DEFAULT_WATCH_PHRASES.iter().map(|phrase| format!("{phrase}\n")).collect::<String>()
    );
    assert_eq!((report.items, report.passed), (19, 11));

    let tsv = fs::read_to_string(&report.report_path).unwrap();
    let lines = tsv.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 20);
    assert_eq!(
        lines[0],
        "kind\tsetting_id\ttext\tllm_reading\tipadic_reading\tformat\treading_match\treading_diff\tnear_duplicates"
    );
    assert!(lines.iter().all(|line| line.split('\t').count() == 9));
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("短文\tG003\t") && line.contains("\t通過\t不一致\t春風:"))
    );

    let summary = fs::read_to_string(&report.summary_path).unwrap();
    assert!(summary.contains("| 短文 | 9 | 5（55.6%） | 3（60.0%） | 1 | 1 / 1 |"), "{summary}");
    assert!(summary.contains("### (a)"));
    assert!(summary.contains("## 5. 文字と音"));

    // A second run reuses the watch list and writes identical output.
    let again = check_generated(&options).unwrap();
    assert!(!again.watch_list_created);
    assert_eq!(fs::read_to_string(&again.report_path).unwrap(), tsv);
    assert_eq!(fs::read_to_string(&again.summary_path).unwrap(), summary);
}

#[test]
fn missing_pilot_files_count_as_empty() {
    let (_temp, options) = setup();
    fs::remove_file(options.generated.join("pilot_passages.tsv")).unwrap();
    let report = check_generated(&options).unwrap();

    assert_eq!(report.missing_files, [PilotKind::Passage]);
    let summary = fs::read_to_string(&report.summary_path).unwrap();
    assert!(summary.contains("`pilot_passages.tsv` が無いため 0 件"));
}
