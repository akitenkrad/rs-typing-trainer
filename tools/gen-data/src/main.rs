use std::path::PathBuf;

use anyhow::Result;
use chrono::NaiveDate;
use clap::Parser;
use gen_data::{
    BizUdGenerationOptions, BundleGeneratedOptions, CheckOptions, FontGenerationOptions, GenerationOptions, PassageGenerationOptions,
    bundle_generated, check_generated, generate, generate_bizud_font, generate_fonts, generate_passages, update_bizud_manifest, update_bizud_notice,
    update_shinonome_manifest, update_shinonome_notice,
};

#[derive(Debug, Parser)]
#[command(about = "Generate deterministic bundled prompt data")]
struct Cli {
    #[arg(long)]
    input: Option<PathBuf>,
    /// Shinonome 0.9.11 source tree. When set, only bundled fonts are generated.
    #[arg(long, conflicts_with_all = ["input", "extra_aozora", "date"])]
    font_source: Option<PathBuf>,
    /// Extracted morisawa-biz-ud-gothic 1.051 source tree.
    #[arg(long, conflicts_with_all = ["input", "extra_aozora", "date"])]
    bizud_source: Option<PathBuf>,
    /// Existing bundled-data NOTICE to update with the Shinonome license and authors.
    #[arg(long)]
    font_notice: Option<PathBuf>,
    /// Existing bundled-data manifest to update with font inputs and outputs.
    #[arg(long)]
    font_manifest: Option<PathBuf>,
    /// Additional `aozora/` directory containing selection.tsv and zips/.
    #[arg(long)]
    extra_aozora: Option<PathBuf>,
    /// Output directory (bundled data or fonts). Required except with --check-generated.
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long, value_parser = parse_date)]
    date: Option<NaiveDate>,
    /// Write only `ja_passages.tsv.gz` (and reconcile its manifest entry);
    /// every other bundled file is left untouched.
    #[arg(long, requires = "input", conflicts_with_all = ["font_source", "bizud_source", "date", "font_notice", "font_manifest"])]
    passages_only: bool,
    /// Check LLM-generated pilot data in this directory (pilot_*.tsv, watch_phrases.txt)
    /// and write pilot_report.tsv and pilot_summary.md. Bundled data is not touched.
    #[arg(long, conflicts_with_all = ["input", "extra_aozora", "out", "date", "font_source", "bizud_source", "font_notice", "font_manifest", "passages_only"])]
    check_generated: Option<PathBuf>,
    /// Bundle only the generated Japanese batches listed by bundle.toml.
    #[arg(
        long,
        conflicts_with_all = [
            "input",
            "extra_aozora",
            "date",
            "font_source",
            "bizud_source",
            "font_notice",
            "font_manifest",
            "passages_only",
            "check_generated",
            "data",
            "report_out"
        ]
    )]
    bundle_generated: Option<PathBuf>,
    /// Bundled data directory read by --check-generated for its core rows.
    #[arg(long, requires = "check_generated", default_value = "data")]
    data: PathBuf,
    /// Directory receiving the --check-generated reports
    /// (default: tools/gen-data/target/regen-out).
    #[arg(long, requires = "check_generated")]
    report_out: Option<PathBuf>,
}

fn parse_date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|error| error.to_string())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(generated) = cli.check_generated {
        let report = check_generated(&CheckOptions {
            generated,
            data: cli.data,
            out: cli
                .report_out
                .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/regen-out")),
        })?;
        for kind in &report.missing_files {
            println!("Missing pilot file: {}", kind.file_name());
        }
        if report.watch_list_created {
            println!("Created the default watch list");
        }
        println!("Checked rows: {}, format passed: {}", report.items, report.passed);
        println!("Report: {}", report.report_path.display());
        println!("Summary: {}", report.summary_path.display());
        return Ok(());
    }
    let out = cli.out.clone().ok_or_else(|| anyhow::anyhow!("--out is required"))?;
    if let Some(generated) = cli.bundle_generated {
        let report = bundle_generated(&BundleGeneratedOptions {
            generated,
            out,
            report_out: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/regen-out"),
        })?;
        println!("Generated Japanese sentences: {}", report.sentences);
        println!("Generated Japanese phrases: {}", report.phrases);
        println!("Generated Japanese passages: {}", report.passages);
        println!("Generated settings: {}", report.settings);
        println!("Excluded generated rows: {}", report.excluded);
        println!("Excluded report: {}", report.excluded_path.display());
        return Ok(());
    }
    if cli.font_source.is_some() || cli.bizud_source.is_some() {
        let shinonome = if let Some(source) = cli.font_source.as_ref() {
            let report = generate_fonts(&FontGenerationOptions {
                source: source.clone(),
                out: out.clone(),
            })?;
            println!("12-dot glyphs: {}", report.dot12_glyphs);
            println!("16-dot glyphs: {}", report.dot16_glyphs);
            println!("Fullwidth glyphs: {}", report.fullwidth_glyphs);
            println!("Halfwidth glyphs: {}", report.halfwidth_glyphs);
            Some((source, report))
        } else {
            None
        };
        let bizud = if let Some(source) = cli.bizud_source.as_ref() {
            let report = generate_bizud_font(&BizUdGenerationOptions {
                source: source.clone(),
                out: out.clone(),
            })?;
            println!("BIZ UD requested glyphs: {}", report.requested_glyphs);
            println!("BIZ UD glyphs: {}", report.glyphs);
            println!("BIZ UD missing glyphs: {}", report.missing_glyphs);
            println!("BIZ UD outline bytes: {}", report.uncompressed_bytes);
            println!("BIZ UD gzip bytes: {}", report.compressed_bytes);
            Some((source, report))
        } else {
            None
        };
        if let Some(notice) = cli.font_notice.as_ref() {
            if let Some((source, _)) = &shinonome {
                update_shinonome_notice(source, notice)?;
            }
            if let Some((source, _)) = &bizud {
                update_bizud_notice(source, notice)?;
            }
        }
        if let Some(manifest) = cli.font_manifest.as_ref() {
            if let Some((_, report)) = &shinonome {
                update_shinonome_manifest(manifest, &out, report)?;
            }
            if let Some((_, report)) = &bizud {
                update_bizud_manifest(manifest, &out, report)?;
            }
        }
        return Ok(());
    }
    if cli.font_notice.is_some() || cli.font_manifest.is_some() {
        anyhow::bail!("--font-notice and --font-manifest require --font-source or --bizud-source");
    }
    if cli.passages_only {
        let report = generate_passages(&PassageGenerationOptions {
            input: cli.input.expect("clap requires --input with --passages-only"),
            extra_aozora: cli.extra_aozora,
            out,
        })?;
        println!("Japanese passage works: {}", report.works);
        println!("Japanese passages: {}", report.passages);
        println!("Japanese passages SHA-256: {}", report.sha256);
        println!("Manifest updated: {}", report.manifest_updated);
        for id in report.missing_aozora_ids {
            println!("Missing Aozora work: {id}");
        }
        return Ok(());
    }
    let input = cli
        .input
        .ok_or_else(|| anyhow::anyhow!("--input, --font-source, or --bizud-source is required"))?;
    let report = generate(&GenerationOptions {
        input,
        extra_aozora: cli.extra_aozora,
        out,
        date: cli.date,
    })?;
    println!("English words: {}", report.en_words);
    println!("Japanese words: {}", report.ja_words);
    println!("English phrases: {}", report.en_phrases);
    println!("Japanese phrases: {}", report.ja_phrases);
    println!("English sentences: {}", report.en_sentences);
    println!("Japanese sentences: {}", report.ja_sentences);
    println!("Japanese passages: {}", report.ja_passages);
    println!("Japanese phrase reading mismatches: {}", report.phrase_reading_mismatches);
    for example in report.phrase_reading_mismatch_examples {
        println!("Japanese phrase reading mismatch: {example}");
    }
    println!("Ruby comparisons: {}, mismatches: {}", report.ruby_compared, report.ruby_mismatches);
    for example in report.ruby_mismatch_examples {
        println!("Ruby mismatch: {example}");
    }
    for id in report.missing_aozora_ids {
        println!("Missing Aozora work: {id}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::Parser;

    #[test]
    fn font_sources_can_be_combined_with_notice_and_manifest() {
        let cli = Cli::try_parse_from([
            "gen-data",
            "--font-source",
            "/tmp/shinonome",
            "--bizud-source",
            "/tmp/bizud",
            "--out",
            "/tmp/out",
            "--font-notice",
            "/tmp/NOTICE",
            "--font-manifest",
            "/tmp/manifest.toml",
        ])
        .unwrap();

        assert!(cli.font_source.is_some());
        assert!(cli.bizud_source.is_some());
        assert!(cli.font_notice.is_some());
        assert!(cli.font_manifest.is_some());
    }

    #[test]
    fn generated_bundle_is_a_standalone_mode() {
        let cli = Cli::try_parse_from(["gen-data", "--bundle-generated", "/tmp/generated", "--out", "/tmp/data"]).unwrap();

        assert_eq!(cli.bundle_generated.as_deref(), Some(std::path::Path::new("/tmp/generated")));
        assert!(
            Cli::try_parse_from([
                "gen-data",
                "--bundle-generated",
                "/tmp/generated",
                "--input",
                "/tmp/input",
                "--out",
                "/tmp/data",
            ])
            .is_err()
        );
    }
}
