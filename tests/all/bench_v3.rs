use std::collections::{BTreeSet, HashSet};

use rand::SeedableRng;
use rand::rngs::StdRng;
use rs_typing_trainer::bench::{
    BENCH_SERIES, BENCH_SERIES_V2, BENCH_V3_SERIES, BenchPrompt, BenchV3Part, BenchV3StageKind, BenchV3StagePool, BenchV3Version,
    PARALLEL_VERSION_COUNT, V2_SELECTION_RULE, generate_v3_parallel_versions, generate_v3_parallel_versions_from_items, generate_v3_stage_pools,
    generate_v3_stage_pools_from_items,
};
use rs_typing_trainer::config::{DataConfig, ErrorMode};
use rs_typing_trainer::data::{DataCatalog, DataKind, Tier};
use rs_typing_trainer::engine::romaji::RomajiJudge;
use rs_typing_trainer::layout::builtin_layout;
use rs_typing_trainer::layout::geometry::geometry;
use tempfile::TempDir;

type PromptKey = (String, Option<String>, String);

fn catalog() -> (TempDir, DataCatalog) {
    let home = TempDir::new().unwrap();
    let data = DataCatalog::load(&DataConfig::default(), home.path()).unwrap();
    (home, data)
}

fn prompt_key(prompt: &BenchPrompt) -> PromptKey {
    (prompt.text.clone(), prompt.reading.clone(), prompt.target.clone())
}

fn versions(part: BenchV3Part, data: &DataCatalog, seed: u64) -> Vec<BenchV3Version> {
    generate_v3_parallel_versions(
        part,
        data,
        &builtin_layout("qwerty").unwrap(),
        &geometry("ansi").unwrap(),
        &mut StdRng::seed_from_u64(seed),
    )
}

fn pools(part: BenchV3Part, data: &DataCatalog) -> Vec<BenchV3StagePool> {
    generate_v3_stage_pools(part, data, &builtin_layout("qwerty").unwrap(), &geometry("ansi").unwrap())
}

fn is_periodic(word: &str) -> bool {
    let bytes = word.as_bytes();
    (1..=3).any(|period| {
        bytes.len() > period && bytes.len().is_multiple_of(period) && bytes.iter().enumerate().all(|(index, byte)| *byte == bytes[index % period])
    })
}

fn has_repeated_bigram(word: &str) -> bool {
    let bigrams = word.as_bytes().windows(2).map(|pair| (pair[0], pair[1])).collect::<Vec<_>>();
    bigrams.len() != bigrams.iter().copied().collect::<HashSet<_>>().len()
}

fn minimum_keystrokes(prompt: &BenchPrompt) -> usize {
    prompt.reading.as_deref().map_or_else(
        || prompt.target.chars().count(),
        |reading| {
            RomajiJudge::new(reading)
                .spelling_variants()
                .into_iter()
                .map(|(_, variants)| variants.into_iter().map(|variant| variant.chars().count()).min().unwrap())
                .sum()
        },
    )
}

const SEEDS: [u64; 6] = [0, 1, 2, 42, 0xB3EC, u64::MAX];

/// Every stage holds exactly its count, except the last, which may be
/// topped up beyond it to reach the part's minimum keystrokes.
fn assert_stage_sizes(version: &BenchV3Version, counts: &[usize]) {
    let sizes = version.stages.iter().map(|stage| stage.end - stage.start).collect::<Vec<_>>();
    assert_eq!(sizes.len(), counts.len(), "{} stage count", version.id);
    let last = counts.len() - 1;
    assert_eq!(sizes[..last], counts[..last], "{} sizes before the last stage", version.id);
    assert!(
        sizes[last] >= counts[last],
        "{} last stage has {} < {}",
        version.id,
        sizes[last],
        counts[last]
    );
}

fn pool_keys(pool: &BenchV3StagePool) -> HashSet<PromptKey> {
    pool.candidates.iter().map(prompt_key).collect()
}

/// Core rows of a stage before the pool is cut to `4 × count`.
fn matching_core_rows(data: &DataCatalog, kind: BenchV3StageKind) -> usize {
    let core = |data_kind: DataKind| {
        data.all_fixed_items()
            .iter()
            .filter(move |item| item.tier == Tier::Core && item.kind == data_kind)
    };
    let reading_in = |item: &rs_typing_trainer::data::DataItem, range: std::ops::RangeInclusive<usize>| {
        item.reading.as_deref().is_some_and(|reading| range.contains(&reading.chars().count()))
    };
    match kind {
        BenchV3StageKind::Warmup => core(DataKind::EnglishWord).count(),
        BenchV3StageKind::Ew3To5 => core(DataKind::EnglishWord)
            .filter(|item| (3..=5).contains(&item.text.chars().count()))
            .count(),
        BenchV3StageKind::Ew6To8 => core(DataKind::EnglishWord)
            .filter(|item| (6..=8).contains(&item.text.chars().count()))
            .count(),
        BenchV3StageKind::Ew9OrMore => core(DataKind::EnglishWord).filter(|item| item.text.chars().count() >= 9).count(),
        BenchV3StageKind::EnglishSentence => core(DataKind::EnglishSentence)
            .filter(|item| (30..=90).contains(&item.text.chars().count()))
            .count(),
        BenchV3StageKind::JwWord2To4 => core(DataKind::JapaneseWord).filter(|item| reading_in(item, 2..=4)).count(),
        BenchV3StageKind::JwWord5To8 => core(DataKind::JapaneseWord).filter(|item| reading_in(item, 5..=8)).count(),
        BenchV3StageKind::JwPhrase6To10 => core(DataKind::JapanesePhrase).filter(|item| reading_in(item, 6..=10)).count(),
        BenchV3StageKind::JwPhrase11To15 => core(DataKind::JapanesePhrase).filter(|item| reading_in(item, 11..=15)).count(),
        BenchV3StageKind::JapaneseSentence => core(DataKind::JapaneseSentence).filter(|item| item.reading.is_some()).count(),
        BenchV3StageKind::Pseudoword => unreachable!("pseudo-words have no core rows"),
    }
}

#[test]
fn bench_v3_is_generated_without_changing_the_active_series() {
    assert_eq!(BENCH_SERIES, BENCH_SERIES_V2);
    assert_eq!(BENCH_V3_SERIES, "bench-v3");
    assert_eq!(V2_SELECTION_RULE, "sha256-v1");

    let (_home, data) = catalog();
    for part in BenchV3Part::ALL {
        let versions = versions(part, &data, 7);
        assert_eq!(versions.len(), usize::from(PARALLEL_VERSION_COUNT));
        for (index, version) in versions.iter().enumerate() {
            assert_eq!(version.id, format!("bench-v3/{}/{:02}", part.as_str(), index + 1));
            assert_eq!(version.part, part);
            assert_eq!(version.parallel_index, u8::try_from(index + 1).unwrap());
            assert_eq!(version.duration_seconds, part.duration_seconds());
            assert_eq!(version.item_timeout_seconds, 0);
            assert_eq!(version.error_mode, ErrorMode::Stop);
            assert_eq!(version.preview_items, 1);
        }
    }
}

#[test]
fn bench_v3_part_durations_and_minimum_keystrokes_match_the_current_protocol() {
    let expected = [
        (BenchV3Part::W, 15, 282),
        (BenchV3Part::EW, 60, 1_125),
        (BenchV3Part::ES, 52, 975),
        (BenchV3Part::JW, 60, 1_125),
        (BenchV3Part::JS, 52, 975),
        (BenchV3Part::PW, 45, 844),
    ];

    for (part, duration_seconds, minimum_keystrokes) in expected {
        assert_eq!(part.duration_seconds(), duration_seconds, "{part:?} duration");
        assert_eq!(part.minimum_keystrokes(), minimum_keystrokes, "{part:?} minimum keystrokes");
    }
}

#[test]
fn bench_v3_english_pools_hold_four_times_the_count_and_japanese_pools_every_row() {
    let (_home, data) = catalog();
    let expected_counts = [
        (BenchV3Part::W, vec![45]),
        (BenchV3Part::EW, vec![88, 56, 38]),
        (BenchV3Part::ES, vec![28]),
        (BenchV3Part::JW, vec![61, 24, 20, 14]),
        (BenchV3Part::JS, vec![20]),
    ];
    for (part, counts) in expected_counts {
        let pools = pools(part, &data);
        assert_eq!(pools.iter().map(|pool| pool.count).collect::<Vec<_>>(), counts, "{part:?}");
        for pool in &pools {
            let matching = matching_core_rows(&data, pool.kind);
            let expected = if matches!(part, BenchV3Part::W | BenchV3Part::JW | BenchV3Part::JS) {
                matching
            } else {
                matching.min(4 * pool.count)
            };
            assert_eq!(pool.candidates.len(), expected, "{:?} pool size", pool.kind);
            assert_eq!(pool_keys(pool).len(), pool.candidates.len(), "{:?} pool has duplicates", pool.kind);
            assert!(pool.candidates.len() >= pool.count, "{:?} pool is smaller than its count", pool.kind);
        }
    }
    // The 5-8 kana word stage has exactly as many core rows as prompts, so
    // every form shows the same 24 words in a new order.
    let jw = pools(BenchV3Part::JW, &data);
    assert_eq!((jw[1].kind, jw[1].count, jw[1].candidates.len()), (BenchV3StageKind::JwWord5To8, 24, 24));
}

#[test]
fn bench_v3_stages_draw_their_count_from_their_pool_without_duplicates() {
    let (_home, data) = catalog();
    for part in BenchV3Part::ALL {
        let pools = pools(part, &data);
        let pool_keys = pools.iter().map(pool_keys).collect::<Vec<_>>();
        for seed in SEEDS {
            for version in versions(part, &data, seed) {
                assert_eq!(
                    version.stages.iter().map(|stage| stage.kind).collect::<Vec<_>>(),
                    pools.iter().map(|pool| pool.kind).collect::<Vec<_>>(),
                    "{} stage order",
                    version.id
                );
                let mut next_start = 0;
                for ((stage, pool), keys) in version.stages.iter().zip(&pools).zip(&pool_keys) {
                    assert_eq!(stage.start, next_start, "{} stage boundary", version.id);
                    let size = stage.end - stage.start;
                    if stage.kind == pools.last().unwrap().kind && part != BenchV3Part::PW {
                        assert!(size >= pool.count, "{} {:?} has {size} < {}", version.id, stage.kind, pool.count);
                    } else {
                        assert_eq!(size, pool.count, "{} {:?} count", version.id, stage.kind);
                    }
                    let drawn = version.prompts[stage.start..stage.end].iter().map(prompt_key).collect::<Vec<_>>();
                    assert_eq!(
                        drawn.iter().collect::<HashSet<_>>().len(),
                        drawn.len(),
                        "{} {:?} repeats a prompt",
                        version.id,
                        stage.kind
                    );
                    assert!(
                        drawn.iter().all(|key| keys.contains(key)),
                        "{} {:?} left its pool",
                        version.id,
                        stage.kind
                    );
                    next_start = stage.end;
                }
                assert_eq!(next_start, version.prompts.len());
            }
        }
    }
}

#[test]
fn bench_v3_draws_change_with_the_seed() {
    let (_home, data) = catalog();
    let set_of = |version: &BenchV3Version, stage: usize| {
        let stage = &version.stages[stage];
        version.prompts[stage.start..stage.end].iter().map(prompt_key).collect::<BTreeSet<_>>()
    };
    for part in [BenchV3Part::W, BenchV3Part::EW] {
        let first = versions(part, &data, 1);
        let second = versions(part, &data, 2);
        for (left, right) in first.iter().zip(&second) {
            assert_ne!(set_of(left, 0), set_of(right, 0), "{} drew the same first stage for two seeds", left.id);
        }
        // Forms of one run are drawn separately as well.
        assert!(first.iter().map(|version| set_of(version, 0)).collect::<BTreeSet<_>>().len() > 1);
    }
}

#[test]
fn bench_v3_warmup_uses_only_core_english_words() {
    let (_home, data) = catalog();
    let core_words = data
        .all_fixed_items()
        .iter()
        .filter(|item| item.tier == Tier::Core && item.kind == DataKind::EnglishWord)
        .map(|item| item.text.clone())
        .collect::<HashSet<_>>();
    for seed in SEEDS {
        for version in versions(BenchV3Part::W, &data, seed) {
            assert!(version.prompts.len() >= 45, "{} has {} words", version.id, version.prompts.len());
            assert!(
                version
                    .prompts
                    .iter()
                    .all(|prompt| core_words.contains(&prompt.text) && prompt.target == prompt.text && prompt.reading.is_none())
            );
        }
    }
}

#[test]
fn bench_v3_pseudowords_stay_deterministic() {
    let (_home, data) = catalog();
    let first = versions(BenchV3Part::PW, &data, 1);
    assert_eq!(first, versions(BenchV3Part::PW, &data, 2));
    let distinct_orders = first
        .iter()
        .map(|version| version.prompts.iter().map(prompt_key).collect::<Vec<_>>())
        .collect::<BTreeSet<_>>()
        .len();
    assert!(distinct_orders >= 7, "PW has only {distinct_orders} distinct orders");
    assert_eq!(
        bench_v3_fingerprint(&first),
        0x8f76_a5be_3166_fe5d,
        "PW fingerprint: {:#018x}",
        bench_v3_fingerprint(&first)
    );
}

#[test]
fn bench_v3_staged_parts_keep_short_to_long_stage_boundaries() {
    let (_home, data) = catalog();

    for seed in SEEDS {
        for version in versions(BenchV3Part::EW, &data, seed) {
            assert_eq!(
                version.stages.iter().map(|stage| stage.kind).collect::<Vec<_>>(),
                [BenchV3StageKind::Ew3To5, BenchV3StageKind::Ew6To8, BenchV3StageKind::Ew9OrMore]
            );
            assert_stage_sizes(&version, &[88, 56, 38]);
            for stage in &version.stages {
                assert!(version.prompts[stage.start..stage.end].iter().all(|prompt| match stage.kind {
                    BenchV3StageKind::Ew3To5 => (3..=5).contains(&prompt.text.chars().count()),
                    BenchV3StageKind::Ew6To8 => (6..=8).contains(&prompt.text.chars().count()),
                    BenchV3StageKind::Ew9OrMore => prompt.text.chars().count() >= 9,
                    _ => false,
                }));
            }
        }

        for version in versions(BenchV3Part::JW, &data, seed) {
            assert_eq!(
                version.stages.iter().map(|stage| stage.kind).collect::<Vec<_>>(),
                [
                    BenchV3StageKind::JwWord2To4,
                    BenchV3StageKind::JwWord5To8,
                    BenchV3StageKind::JwPhrase6To10,
                    BenchV3StageKind::JwPhrase11To15,
                ]
            );
            assert_stage_sizes(&version, &[61, 24, 20, 14]);
            for stage in &version.stages {
                assert!(version.prompts[stage.start..stage.end].iter().all(|prompt| {
                    let length = prompt.reading.as_deref().unwrap().chars().count();
                    match stage.kind {
                        BenchV3StageKind::JwWord2To4 => (2..=4).contains(&length),
                        BenchV3StageKind::JwWord5To8 => (5..=8).contains(&length),
                        BenchV3StageKind::JwPhrase6To10 => (6..=10).contains(&length),
                        BenchV3StageKind::JwPhrase11To15 => (11..=15).contains(&length),
                        _ => false,
                    }
                }));
            }
        }
    }
}

/// `minimum_keystrokes` is 1.5 × what 150 WPM types in the part's duration.
/// A random draw that falls short is topped up in its last stage, so every
/// form keeps that 50 % margin.
#[test]
fn bench_v3_each_part_has_a_fifty_percent_keystroke_margin() {
    let (_home, data) = catalog();
    for part in BenchV3Part::ALL {
        for seed in SEEDS.into_iter().chain(100..140) {
            for version in versions(part, &data, seed) {
                let keystrokes = version.prompts.iter().map(minimum_keystrokes).sum::<usize>();
                assert!(
                    keystrokes >= part.minimum_keystrokes(),
                    "{} has {keystrokes} keystrokes, below {}",
                    version.id,
                    part.minimum_keystrokes()
                );
            }
        }
    }
}

/// The top-up stops as soon as the minimum is reached: without the last
/// appended prompt the part would still fall short.
#[test]
fn bench_v3_top_up_adds_only_what_the_minimum_needs() {
    let (_home, data) = catalog();
    for part in BenchV3Part::ALL {
        let counts = pools(part, &data).iter().map(|pool| pool.count).collect::<Vec<_>>();
        let mut topped_up = 0;
        for seed in SEEDS.into_iter().chain(100..140) {
            for version in versions(part, &data, seed) {
                if version.prompts.len() > counts.iter().sum::<usize>() {
                    topped_up += 1;
                    let without_last = version.prompts[..version.prompts.len() - 1].iter().map(minimum_keystrokes).sum::<usize>();
                    assert!(without_last < part.minimum_keystrokes(), "{} was topped up past the minimum", version.id);
                }
            }
        }
        if part == BenchV3Part::PW {
            assert_eq!(topped_up, 0);
        }
    }
}

/// Even the worst draw reaches the minimum: the shortest `count` candidates
/// of every stage before the last, then every candidate of the last stage.
#[test]
fn bench_v3_worst_draw_can_still_be_topped_up_to_the_minimum() {
    let (_home, data) = catalog();
    for part in BenchV3Part::ALL {
        let pools = pools(part, &data);
        let (last, earlier) = pools.split_last().unwrap();
        let shortest = earlier
            .iter()
            .map(|pool| {
                let mut keystrokes = pool.candidates.iter().map(minimum_keystrokes).collect::<Vec<_>>();
                keystrokes.sort_unstable();
                keystrokes[..pool.count].iter().sum::<usize>()
            })
            .sum::<usize>();
        let whole_last = last.candidates.iter().map(minimum_keystrokes).sum::<usize>();
        assert!(
            shortest + whole_last >= part.minimum_keystrokes(),
            "{part:?} worst case {} < {}",
            shortest + whole_last,
            part.minimum_keystrokes()
        );
    }
}

#[test]
fn bench_v3_stage_counts_are_fixed_except_for_the_last_stage_top_up() {
    let (_home, data) = catalog();
    let expected = [
        (BenchV3Part::W, vec![45]),
        (BenchV3Part::EW, vec![88, 56, 38]),
        (BenchV3Part::ES, vec![28]),
        (BenchV3Part::JW, vec![61, 24, 20, 14]),
        (BenchV3Part::JS, vec![20]),
        (BenchV3Part::PW, vec![240]),
    ];

    for seed in SEEDS {
        for (part, expected_stages) in &expected {
            for version in versions(*part, &data, seed) {
                if *part == BenchV3Part::PW {
                    let actual = version.stages.iter().map(|stage| stage.end - stage.start).collect::<Vec<_>>();
                    assert_eq!(&actual, expected_stages, "{}", version.id);
                } else {
                    assert_stage_sizes(&version, expected_stages);
                }
            }
        }
    }
    // Pseudo-words are fixed, so their keystrokes are too.
    let pw = &versions(BenchV3Part::PW, &data, 0)[0];
    assert_eq!(pw.prompts.iter().map(minimum_keystrokes).sum::<usize>(), 1_080);
}

#[test]
fn bench_v3_uses_only_matching_core_rows_and_keeps_sentence_text() {
    let (_home, data) = catalog();
    let core = data
        .all_fixed_items()
        .iter()
        .filter(|item| item.tier == Tier::Core)
        .map(|item| (item.kind, item.text.clone(), item.reading.clone()))
        .collect::<HashSet<_>>();
    let real_english_words = data
        .fixed_items(DataKind::EnglishWord)
        .into_iter()
        .map(|item| item.text.to_ascii_lowercase())
        .collect::<HashSet<_>>();

    for part in BenchV3Part::ALL {
        let version = &versions(part, &data, 3)[0];
        for (stage_index, stage) in version.stages.iter().enumerate() {
            for prompt in &version.prompts[stage.start..stage.end] {
                let expected_kind = match (part, stage.kind) {
                    (BenchV3Part::W | BenchV3Part::EW, _) => Some(DataKind::EnglishWord),
                    (BenchV3Part::ES, _) => Some(DataKind::EnglishSentence),
                    (BenchV3Part::JW, BenchV3StageKind::JwWord2To4 | BenchV3StageKind::JwWord5To8) => Some(DataKind::JapaneseWord),
                    (BenchV3Part::JW, BenchV3StageKind::JwPhrase6To10 | BenchV3StageKind::JwPhrase11To15) => Some(DataKind::JapanesePhrase),
                    (BenchV3Part::JS, _) => Some(DataKind::JapaneseSentence),
                    (BenchV3Part::PW, _) => None,
                    _ => panic!("unexpected stage {stage_index} for {part:?}"),
                };
                if let Some(kind) = expected_kind {
                    assert!(
                        core.contains(&(kind, prompt.text.clone(), prompt.reading.clone())),
                        "missing core row: {part:?} {prompt:?}"
                    );
                } else {
                    let word = prompt.text.to_ascii_lowercase();
                    assert!(!real_english_words.contains(&word), "pseudoword matches bundled word {word:?}");
                    assert!(!is_periodic(&word), "periodic pseudoword {word:?}");
                    assert!(!has_repeated_bigram(&word), "repeated bigram in {word:?}");
                }
            }
        }
        if part == BenchV3Part::ES {
            // Checked on the pool, which every draw comes from.
            let pool = &pools(part, &data)[0].candidates;
            assert!(pool.iter().all(|prompt| (30..=90).contains(&prompt.text.chars().count())));
            assert!(pool.iter().any(|prompt| prompt.text.chars().any(char::is_uppercase)));
            assert!(
                pool.iter()
                    .any(|prompt| prompt.text.chars().any(|character| character.is_ascii_punctuation()))
            );
        }
        if part == BenchV3Part::JS {
            let pool = &pools(part, &data)[0].candidates;
            assert!(pool.iter().any(|prompt| prompt.text.contains('。') || prompt.text.contains('、')));
        }
    }
}

#[test]
fn bench_v3_selection_is_independent_of_input_row_order() {
    let (_home, data) = catalog();
    let layout = builtin_layout("qwerty").unwrap();
    let keyboard = geometry("ansi").unwrap();
    let items = data.all_fixed_items().to_vec();
    let mut reversed = items.clone();
    reversed.reverse();

    for part in BenchV3Part::ALL {
        assert_eq!(
            generate_v3_stage_pools_from_items(part, &items, &layout, &keyboard),
            generate_v3_stage_pools_from_items(part, &reversed, &layout, &keyboard),
            "{part:?} pools depend on bundled row order"
        );
        let forward = generate_v3_parallel_versions_from_items(part, &items, &layout, &keyboard, &mut StdRng::seed_from_u64(9));
        let backward = generate_v3_parallel_versions_from_items(part, &reversed, &layout, &keyboard, &mut StdRng::seed_from_u64(9));
        assert_eq!(forward, backward, "{part:?} depends on bundled row order");
    }
}

fn bench_v3_fingerprint(versions: &[BenchV3Version]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for version in versions {
        for value in std::iter::once(version.id.as_str()).chain(
            version
                .prompts
                .iter()
                .flat_map(|prompt| [prompt.text.as_str(), prompt.reading.as_deref().unwrap_or(""), prompt.target.as_str()]),
        ) {
            for byte in value.bytes().chain(std::iter::once(0xff)) {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    hash
}

fn pool_fingerprint(pools: &[BenchV3StagePool]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for pool in pools {
        let count = pool.count.to_string();
        let header = [format!("{:?}", pool.kind), count];
        for value in header.iter().map(String::as_str).chain(
            pool.candidates
                .iter()
                .flat_map(|prompt| [prompt.text.as_str(), prompt.reading.as_deref().unwrap_or(""), prompt.target.as_str()]),
        ) {
            for byte in value.bytes().chain(std::iter::once(0xff)) {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    hash
}

#[test]
fn every_bench_v3_stage_pool_stays_unchanged() {
    let (_home, data) = catalog();
    let actual = BenchV3Part::ALL.map(|part| pool_fingerprint(&pools(part, &data)));

    assert_eq!(
        actual,
        [
            0x6794_8d55_9e3f_9ffa,
            0x09d3_2422_110d_1b2c,
            0xcd72_04b4_7be1_3d70,
            0x2ea4_873b_738b_17ed,
            0xa38f_750f_9fab_c297,
            0x6e43_177f_b746_e69d,
        ],
        "bench-v3 pool fingerprints: {actual:#018x?}"
    );
}
