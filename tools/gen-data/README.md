# Bundled data generator

This directory is an independent Cargo project. It is intentionally outside the application package so the embedded morphological dictionary and archive readers do not become application dependencies.

## Toolchain and dictionary

The generator pins lindera 6.2.0 and enables its `embed-ipadic` feature. During the first build, `lindera-ipadic` downloads `mecab-ipadic-2.7.0-20250920.tar.gz` from `https://Lindera.dev/`, verifies it with the checksum recorded by the crate, builds the dictionary, and embeds it in the generator binary. `tools/gen-data/.cargo/config.toml` points `LINDERA_BUILD_DICTIONARY_CACHE_DIR` at the ignored `target/lindera-cache` directory. An environment value can override that location.

The generator uses IPADIC's `reading` field and never its `pronunciation` field. Sentence readings preserve the written particles `は`, `へ`, and `を`; ruby readings override morphological readings at annotated positions. A sentence containing a token whose reading is `*` is excluded. Japanese words are counted by IPADIC base form, and each base form is segmented again so its reading is obtained from the base form rather than copied from an inflected occurrence.

The authored Japanese phrase source is `phrases/ja_phrases.tsv`. The generator validates every row instead of discarding invalid rows, ranks rows by reading length with source order as the tie-breaker, and emits every row with `tier=core`. It also compares the authored reading with an IPADIC reading and writes mismatches to `target/regen-out/ja_phrases_mismatch.tsv` without changing the source.

## Inputs

Use the supplied input directory, or recreate its layout with:

```sh
tools/gen-data/sources/fetch.sh /path/to/p4in
```

The script waits two seconds after each download. Existing non-empty files are left in place. `sources/aozora_selection.tsv` records the selected Japanese works, and `sources/public_domain_books.tsv` records the number, title, and author of each selected public-domain English book.

The same script downloads `shinonome-0.9.11p1.tar.bz2` over the upstream HTTP URL, verifies SHA-256 `95663c95c92ba5765f63ccbdf033eb93b707be01812a989c548db943479c838f`, and extracts it under `shinonome/`. It also downloads BIZ UD Gothic v1.051 as `bizud/v1.051.zip`, verifies SHA-256 `73b7fc086ed39d00219437b68593e86aa535c8590d9975936f7f45e8b3f94bde`, and extracts `morisawa-biz-ud-gothic-1.051/` under `bizud/`.

## Generate

From the repository root:

```sh
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --input /path/to/p4in --extra-aozora /path/to/extra/aozora --out data/
```

Pass `--date YYYY-MM-DD` to choose the date in `data/manifest.toml`. Without it, the generator uses the latest modification date among the input files. It never uses the execution time.

Generate the cached bitmap fonts and reconcile their notices and manifest entries with:

```sh
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --font-source /path/to/p4in/shinonome/shinonome-0.9.11 \
  --bizud-source /path/to/p4in/bizud/morisawa-biz-ud-gothic-1.051 \
  --out data/font --font-notice data/NOTICE --font-manifest data/manifest.toml
```

The Shinonome part of the font command reads only the 12-dot and 16-dot JIS X 0208/JIS X 0201 BDF files. It emits Unicode-sorted fixed records in deterministic gzip streams and converts `LICENSE` and `AUTHORS` from EUC-JP to UTF-8. The BIZ UD part reads `BIZUDGothic-Regular.ttf` and retains the ASCII U+0020–U+007E and JIS X 0208 characters that the font maps. It records the requested, retained, and missing counts and copies the full `OFL.txt` into its NOTICE block. Both parts can be run together or separately; each reconciles its dedicated NOTICE and manifest blocks idempotently without removing the other.

Run the font command after the data command: the data command rewrites `data/NOTICE` and `data/manifest.toml` from scratch and drops the font blocks, which the font command then restores. The manifest records both archives, every source file read, and every generated font. When an archive sits next to its extracted directory, as `fetch.sh` leaves it, the font command verifies its SHA-256 and stops on a mismatch.

The font files start with the 8-byte magic `SHNFONT\0`, a format version byte (1), the dot height, the halfwidth and fullwidth dot widths, a little-endian `u32` glyph count, and four reserved bytes. Each glyph record is a little-endian `u32` Unicode scalar value, a width byte, and one little-endian `u16` per dot row with the leftmost dot in the most significant bit. Records are sorted by code point.

`bizud-gothic.outl.gz` is a deterministic gzip stream whose uncompressed data starts with the 8-byte magic `BIZOUTL\0`, a little-endian `u16` format version (1), `units_per_em` as `u16`, ascender and descender as `i16`, and the glyph count as `u32`. Glyphs are sorted by Unicode scalar value. Each glyph stores a `u32` scalar, a `u16` horizontal advance, a `u32` command-byte length, and the command bytes. Opcodes 0–4 are `moveTo`, `lineTo`, `quadTo`, `curveTo`, and `close`; every point coordinate is rounded to an integer font unit and stored as a zigzag unsigned varint delta from the preceding point. Control points participate in that same point sequence. Hinting instructions and all other TTF tables are omitted. Gzip mtime is zero.

`--extra-aozora` is optional and points directly to a directory containing `selection.tsv` and `zips/`. Missing archives in that supplemental selection are reported and skipped. The generator writes gzip-compressed TSV files to the selected output directory and review candidates to `tools/gen-data/review/`. Repeated writes are content-aware and replace changed files atomically. Gzip timestamps are fixed at zero; sampling uses a fixed seed and an in-tree FNV-1a implementation; maps and tie-breaking use sorted order.

English phrases use the same Tatoeba CC0 processing, blocklist, printable-ASCII check, duplicate handling, and tier calculation as English sentences, with a 10–29 character range instead of 30–90. For English phrases and sentences made entirely of one or more quoted dialogue parts, the generator removes the surrounding double quotes, trims each part, and joins the parts with one ASCII space before applying the length filter.

Japanese phrase surfaces reject ASCII alphanumerics, whitespace, and `、`/`。`; readings must contain 6–20 hiragana, long-vowel marks, or `！`/`？`. Surfaces and readings must each be unique. The IPADIC comparison uses the sentence-reading path: katakana readings are converted to hiragana, written particles `は`, `へ`, and `を` are preserved, and written `！`/`？` are retained.

## Japanese passages

`data/ja_passages.tsv.gz` holds passages of three to five consecutive sentences taken from one Aozora Bunko paragraph (one body line). Each row is `text<TAB>reading<TAB>work ID<TAB>author<TAB>ext`. Every sentence of a passage must pass the same conditions as a Japanese sentence: 15–45 characters, the allowed characters and punctuation, balanced quotes, no gaiji, no unknown IPADIC reading, and the same reading rules. `overrides/ja_sentences.tsv` applies to each sentence: `-` removes the sentence and cuts the passage there, and a reading replaces the generated one. A sentence that fails, or the end of a paragraph, cuts the run of sentences.

Each run of at least three usable sentences is split into chunks of three to five sentences of nearly equal size. The sentence texts are joined without a separator, and so are their readings. A chunk longer than 160 characters drops sentences from its end until it fits; a chunk that would fall below three sentences is skipped. Each work contributes at most 8 passages, sampled with the fixed seed `JA_PASSAGE_SEED` mixed with the work ID through FNV-1a. Duplicate texts are removed, keeping the first work in ID order. Rows are ordered by work ID and position in the body. Only works listed in `data/aozora_works.tsv.gz` are used.

To write the passages without touching any other bundled file, run:

```sh
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --passages-only --input /path/to/p4in --out data/
```

This mode needs only `aozora/selection.tsv` and `aozora/zips/` under the input directory, and reads `data/aozora_works.tsv.gz` for the work list. It writes `data/ja_passages.tsv.gz` and, when `data/manifest.toml` exists, sets its `ja_passages` filter line, its `ja_passages.tsv.gz` output block, and its NOTICE hash, leaving every other line unchanged. Use it instead of the full command when `data/ja_words.tsv.gz` or other outputs carry hand edits that a full regeneration would discard. The full command also writes the passages.

Check that each downloaded archive matches its SHA-256 in the `[[inputs]]` of `data/manifest.toml` before generating; remove any archive that does not match.

## Checking generated Japanese data

`generated/` holds LLM-generated Japanese pilot data: `pilot_sentences.tsv` (`text<TAB>reading<TAB>setting_id`), `pilot_phrases.tsv` (`surface<TAB>reading<TAB>setting_id`), and `pilot_passages.tsv` (`text<TAB>reading<TAB>setting_id`), without header lines. Check them with:

```sh
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --check-generated tools/gen-data/generated --data data/
```

This mode reads the bundled `tier=core` rows of `data/ja_sentences.tsv.gz` and `data/ja_phrases.tsv.gz` and writes only `target/regen-out/pilot_report.tsv` and `target/regen-out/pilot_summary.md` (`--report-out DIR` chooses another directory). It never writes to `data/`. A missing pilot file counts as empty. When `generated/watch_phrases.txt` (one expression per line) is missing, it is created with a default list.

Generated sentences and each sentence in a generated passage may contain the U+30FC long-vowel mark (`ー`). The Aozora Bunko extraction conditions remain unchanged and still reject it.

- Format: sentences and every `。`-terminated sentence of a passage get the sentence text and reading conditions; passages must also have 3–5 sentences and at most 160 characters; phrases get the phrase source conditions plus surface and reading uniqueness. Each failure reason is recorded.
- Readings: the text is read with IPADIC under the sentence-reading rules (without ruby) and compared exactly with the LLM reading; phrases use the phrase comparison. Differences are reported per IPADIC token, and texts containing a token with reading `*` are counted separately.
- Near duplicates: character 3-gram Jaccard coefficient of 0.5 or more, among generated rows and against the bundled core rows.
- Phrasing: watch-list rates, the ten most frequent sentence endings (last two morphemes before `。`), and the ten most frequent adverbs, with the core Aozora sentences as a reference.
- Characters and sounds: kanji ratio and youon, sokuon, and hatsuon per 100 reading characters, compared with the core Aozora sentences.

## Bundling generated Japanese data

`generated/bundle.toml` lists the batch directories to bundle. Write the list on one line, for example `batches = ["batch01", "batch02"]`; the reader does not accept a list split across lines. Files directly under `generated/`, including the original pilot files, are not selected unless a batch is listed. Bundle only the generated datasets with:

```sh
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --bundle-generated tools/gen-data/generated --out data/
```

For every listed batch, this mode reads `pilot_sentences.tsv`, `pilot_phrases.tsv`, `pilot_passages.tsv`, and `settings.tsv`. It keeps the LLM-authored reading, writes accepted rows in `setting_id` order with `tier=core`, and emits `ja_gen_sentences.tsv.gz`, `ja_gen_phrases.tsv.gz`, `ja_gen_passages.tsv.gz`, and the referenced rows of `gen_settings.tsv.gz`. The genre-to-English mapping is fixed in the generator; an unknown genre is an error.

Rows are excluded in this order: the same format checks as `--check-generated`; exact duplicates against the existing bundled file or an earlier accepted generated row; and character 3-gram Jaccard similarity of at least 0.5. Near-duplicate phrases and sentences are compared with existing `tier=core` rows and earlier accepted generated rows; passages are compared with earlier accepted generated passages. Exclusions are written as `kind<TAB>setting_id<TAB>text<TAB>reason` to `target/regen-out/bundle_excluded.tsv`.

`generated/reading_overrides.tsv` has the header `kind<TAB>text<TAB>reading`, where `kind` is `sentence`, `phrase`, or `passage`. A replacement reading is used before format checks, while `-` excludes the row with reason `override-excluded`. The bundling command records `bundle.toml`, the override file, and every selected batch input in `data/manifest.toml`; it also reconciles only the generated filters and outputs and the generated-text section of `data/NOTICE`. Gzip timestamps are zero and repeated runs are byte-for-byte deterministic. The full data generation command calls the same bundling function after writing its base outputs, so it retains the generated datasets, manifest entries, and NOTICE section.

## Review and overrides

- `review/ja_words_top600.tsv`: surface, reading, rank, and ruby comparison result.
- `review/ja_sentences_candidates.tsv`: text, reading, and source work ID.
- `overrides/ja_readings.tsv`: `surface<TAB>reading`, or `surface<TAB>-` to exclude the word.
- `overrides/ja_sentences.tsv`: `text<TAB>reading`, or `text<TAB>-` to exclude the sentence.
- `reviewed/ja_words.tsv` and `reviewed/ja_sentences.tsv`: immutable hand-reviewed pairs emitted with `tier=core`.

Run the generator again after changing an override file.
