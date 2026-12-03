use std::fs;
use std::io::Read;

use gen_data::{BundleGeneratedOptions, bundle_generated, gzip_deterministic};
use tempfile::TempDir;

fn gzip_text(path: &std::path::Path) -> String {
    let mut text = String::new();
    flate2::read::GzDecoder::new(fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    text
}

fn write_gzip(path: &std::path::Path, text: &str) {
    fs::write(path, gzip_deterministic(text.as_bytes()).unwrap()).unwrap();
}

fn setup() -> (TempDir, BundleGeneratedOptions) {
    let temp = TempDir::new().unwrap();
    let generated = temp.path().join("generated");
    let batch = generated.join("batch01");
    let data = temp.path().join("data");
    let report_out = temp.path().join("report");
    fs::create_dir_all(&batch).unwrap();
    fs::create_dir_all(&data).unwrap();
    fs::write(generated.join("bundle.toml"), "batches = [\"batch01\"]\n").unwrap();
    fs::write(generated.join("reading_overrides.tsv"), "kind\ttext\treading\n").unwrap();
    fs::write(
        batch.join("settings.tsv"),
        "setting_id\tgenre\tregister\tnarrator\tscene\ttopic\tprompt\n\
G001\t随筆\tだ・である\t会社員\t現代の都市\t仕事\tprompts/template.md\n",
    )
    .unwrap();
    fs::write(batch.join("pilot_phrases.tsv"), "").unwrap();
    fs::write(batch.join("pilot_passages.tsv"), "").unwrap();
    write_gzip(
        &data.join("ja_sentences.tsv.gz"),
        "駅前の時計を見上げながら、友人を静かに待っていた。\tえきまえのとけいをみあげながら、ゆうじんをしずかにまっていた。\t000001\t作者\tcore\n",
    );
    write_gzip(&data.join("ja_phrases.tsv.gz"), "冷えたすいか\tひえたすいか\t1\tcore\n");
    write_gzip(
        &data.join("ja_passages.tsv.gz"),
        "朝の窓辺で新聞をゆっくり開いた。湯気の立つ茶を一口だけ飲んだ。遠くの踏切が静かに鳴っていた。\tあさのまどべでしんぶんをゆっくりひらいた。ゆげのたつちゃをひとくちだけのんだ。とおくのふみきりがしずかになっていた。\t000001\t作者\text\n",
    );
    fs::write(
        data.join("manifest.toml"),
        "generated_date = \"2026-11-14\"\nlegacy_key = \"keep exactly\"\n\n[filters]\nlegacy = \"unchanged\"\n\n[[inputs]]\npath = \"legacy/input\"\nsha256 = \"abc\"\n\n[[outputs]]\npath = \"ja_sentences.tsv.gz\"\ncount = 1\nsha256 = \"old\"\n",
    )
    .unwrap();
    fs::write(data.join("NOTICE"), "Existing notice body.\n").unwrap();
    let options = BundleGeneratedOptions {
        generated,
        out: data,
        report_out,
    };
    (temp, options)
}

#[test]
fn bundle_excludes_format_exact_near_and_override_rows() {
    let (_temp, options) = setup();
    fs::write(
        options.generated.join("batch01/pilot_sentences.tsv"),
        "短い。\tみじかい。\tG001\n\
駅前の時計を見上げながら、友人を静かに待っていた。\tえきまえのとけいをみあげながら、ゆうじんをしずかにまっていた。\tG001\n\
駅前の時計を見上げながら、友人を静かに待っている。\tえきまえのとけいをみあげながら、ゆうじんをしずかにまっている。\tG001\n\
夕暮れの台所で、古い時計の音を一人で聞いていた。\tゆうぐれのだいどころで、ふるいとけいのおとをひとりできいていた。\tG001\n\
雨上がりの歩道で、濡れた街路樹の葉を静かに眺めた。\tあめあがりのほどうで、ぬれたがいろじゅのはをしずかにながめた。\tG001\n",
    )
    .unwrap();
    fs::write(
        options.generated.join("reading_overrides.tsv"),
        "kind\ttext\treading\n\
sentence\t夕暮れの台所で、古い時計の音を一人で聞いていた。\t-\n",
    )
    .unwrap();

    let report = bundle_generated(&options).unwrap();

    assert_eq!(report.sentences, 1);
    assert_eq!(report.excluded, 4);
    let excluded = fs::read_to_string(options.report_out.join("bundle_excluded.tsv")).unwrap();
    assert!(excluded.contains("format:"), "{excluded}");
    assert!(excluded.contains("exact-duplicate:text"), "{excluded}");
    assert!(excluded.contains("near-duplicate:"), "{excluded}");
    assert!(excluded.contains("override-excluded"), "{excluded}");
    assert_eq!(
        gzip_text(&options.out.join("ja_gen_sentences.tsv.gz")),
        "雨上がりの歩道で、濡れた街路樹の葉を静かに眺めた。\tあめあがりのほどうで、ぬれたがいろじゅのはをしずかにながめた。\tG001\tcore\n"
    );
}

#[test]
fn phrase_exact_duplicate_checks_both_surface_and_reading() {
    let (_temp, options) = setup();
    fs::write(options.generated.join("batch01/pilot_sentences.tsv"), "").unwrap();
    fs::write(
        options.generated.join("batch01/pilot_phrases.tsv"),
        "冷えたすいか\tつめたいすいか\tG001\n\
夏の果物\tひえたすいか\tG001\n\
窓辺の古時計\tまどべのふるどけい\tG001\n",
    )
    .unwrap();

    let report = bundle_generated(&options).unwrap();

    assert_eq!(report.phrases, 1);
    let excluded = fs::read_to_string(options.report_out.join("bundle_excluded.tsv")).unwrap();
    assert!(excluded.contains("exact-duplicate:surface"), "{excluded}");
    assert!(excluded.contains("exact-duplicate:reading"), "{excluded}");
}

#[test]
fn unknown_genre_is_an_error() {
    let (_temp, options) = setup();
    fs::write(
        options.generated.join("batch01/settings.tsv"),
        "setting_id\tgenre\tregister\tnarrator\tscene\ttopic\tprompt\nG001\t未知の文体\t常体\t私\t町\t仕事\tprompt\n",
    )
    .unwrap();
    fs::write(
        options.generated.join("batch01/pilot_sentences.tsv"),
        "雨上がりの歩道で、濡れた街路樹の葉を静かに眺めた。\tあめあがりのほどうで、ぬれたがいろじゅのはをしずかにながめた。\tG001\n",
    )
    .unwrap();

    let error = bundle_generated(&options).unwrap_err().to_string();

    assert!(error.contains("未知の文体"), "{error}");
}

#[test]
fn bundling_twice_is_identical_and_preserves_existing_manifest_and_notice() {
    let (_temp, options) = setup();
    fs::write(
        options.generated.join("batch01/pilot_sentences.tsv"),
        "雨上がりの歩道で、濡れた街路樹の葉を静かに眺めた。\tあめあがりのほどうで、ぬれたがいろじゅのはをしずかにながめた。\tG001\n",
    )
    .unwrap();

    bundle_generated(&options).unwrap();
    let names = [
        "ja_gen_sentences.tsv.gz",
        "ja_gen_phrases.tsv.gz",
        "ja_gen_passages.tsv.gz",
        "gen_settings.tsv.gz",
        "manifest.toml",
        "NOTICE",
    ];
    let first = names.map(|name| fs::read(options.out.join(name)).unwrap());
    bundle_generated(&options).unwrap();
    let second = names.map(|name| fs::read(options.out.join(name)).unwrap());

    assert_eq!(first, second);
    let manifest = fs::read_to_string(options.out.join("manifest.toml")).unwrap();
    assert!(manifest.starts_with("generated_date = \"2026-11-14\"\nlegacy_key = \"keep exactly\""));
    assert!(manifest.contains("path = \"legacy/input\"\nsha256 = \"abc\""));
    assert!(manifest.contains("path = \"ja_sentences.tsv.gz\"\ncount = 1\nsha256 = \"old\""));
    let notice = fs::read_to_string(options.out.join("NOTICE")).unwrap();
    assert!(notice.starts_with("Existing notice body.\n"));
    assert_eq!(notice.matches("Generated Japanese text").count(), 1);
}

#[test]
fn bundling_preserves_notice_sections_after_the_generated_section() {
    let (_temp, options) = setup();
    fs::write(options.generated.join("batch01/pilot_sentences.tsv"), "").unwrap();
    bundle_generated(&options).unwrap();
    let notice_path = options.out.join("NOTICE");
    let mut notice = fs::read_to_string(&notice_path).unwrap();
    notice.push_str("\nFollowing section\n=================\n\nMust remain byte-for-byte.\n");
    fs::write(&notice_path, &notice).unwrap();

    bundle_generated(&options).unwrap();

    let updated = fs::read_to_string(notice_path).unwrap();
    assert!(updated.contains("Following section\n=================\n\nMust remain byte-for-byte.\n"));
    assert_eq!(updated.matches("Generated Japanese text").count(), 1);
}
