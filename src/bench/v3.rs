use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use super::{
    BenchPrompt, PARALLEL_VERSION_COUNT, generate_candidates, japanese_prompt, markov_model_from_core_items, select_english_by_sha,
    select_japanese_by_sha, select_pseudowords, source_class_shares,
};
use crate::config::ErrorMode;
use crate::data::{DataCatalog, DataItem, DataKind, Tier};
use crate::engine::romaji::RomajiJudge;
use crate::layout::KeyboardLayout;
use crate::layout::geometry::KeyboardGeometry;

pub const BENCH_V3_SERIES: &str = "bench-v3";

const W_COUNT: usize = 45;
const EW_COUNTS: [usize; 3] = [88, 56, 38];
const ES_COUNT: usize = 28;
const JW_COUNTS: [usize; 4] = [61, 24, 20, 14];
const JS_COUNT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BenchV3Part {
    W,
    EW,
    ES,
    JW,
    JS,
    PW,
}

impl BenchV3Part {
    pub const ALL: [Self; 6] = [Self::W, Self::EW, Self::ES, Self::JW, Self::JS, Self::PW];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::W => "W",
            Self::EW => "EW",
            Self::ES => "ES",
            Self::JW => "JW",
            Self::JS => "JS",
            Self::PW => "PW",
        }
    }

    pub const fn next(self) -> Option<Self> {
        match self {
            Self::W => Some(Self::EW),
            Self::EW => Some(Self::ES),
            Self::ES => Some(Self::JW),
            Self::JW => Some(Self::JS),
            Self::JS => Some(Self::PW),
            Self::PW => None,
        }
    }

    pub const fn language(self) -> &'static str {
        match self {
            Self::JW | Self::JS => "ja",
            Self::W | Self::EW | Self::ES | Self::PW => "en",
        }
    }

    pub const fn duration_seconds(self) -> u64 {
        match self {
            Self::W => 15,
            Self::ES | Self::JS => 52,
            Self::PW => 45,
            Self::EW | Self::JW => 60,
        }
    }

    pub const fn minimum_keystrokes(self) -> usize {
        match self {
            Self::W => 282,
            Self::ES | Self::JS => 975,
            Self::PW => 844,
            Self::EW | Self::JW => 1_125,
        }
    }

    const fn seed_tag(self) -> u64 {
        match self {
            Self::W => 0,
            Self::EW => 1,
            Self::ES => 2,
            Self::JW => 3,
            Self::JS => 4,
            Self::PW => 5,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BenchV3ResultSummary {
    pub id: String,
    pub part: BenchV3Part,
    pub wpm: f64,
    pub accuracy: f64,
    pub comparison: super::BenchComparison,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BenchV3Resume {
    pub part: BenchV3Part,
    pub parallel_index: u8,
    pub completed: Vec<BenchV3ResultSummary>,
}

pub fn parse_v3_bench_id(id: &str) -> Option<(BenchV3Part, u8)> {
    let mut fields = id.split('/');
    if fields.next()? != BENCH_V3_SERIES {
        return None;
    }
    let part = match fields.next()? {
        "W" => BenchV3Part::W,
        "EW" => BenchV3Part::EW,
        "ES" => BenchV3Part::ES,
        "JW" => BenchV3Part::JW,
        "JS" => BenchV3Part::JS,
        "PW" => BenchV3Part::PW,
        _ => return None,
    };
    let parallel_field = fields.next()?;
    if parallel_field.len() != 2 || !parallel_field.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let parallel_index = parallel_field.parse().ok()?;
    (fields.next().is_none() && (1..=PARALLEL_VERSION_COUNT).contains(&parallel_index)).then_some((part, parallel_index))
}

pub fn is_v3_bench_id(id: &str) -> bool {
    parse_v3_bench_id(id).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BenchV3StageKind {
    Warmup,
    Ew3To5,
    Ew6To8,
    Ew9OrMore,
    EnglishSentence,
    JwWord2To4,
    JwWord5To8,
    JwPhrase6To10,
    JwPhrase11To15,
    JapaneseSentence,
    Pseudoword,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchV3Stage {
    pub kind: BenchV3StageKind,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchV3Version {
    pub id: String,
    pub part: BenchV3Part,
    pub parallel_index: u8,
    pub duration_seconds: u64,
    pub item_timeout_seconds: u64,
    pub error_mode: ErrorMode,
    pub preview_items: usize,
    pub prompts: Vec<BenchPrompt>,
    pub stages: Vec<BenchV3Stage>,
}

/// Generates the eight forms of `part`.
///
/// `W` draws [`W_COUNT`] words from every core English word on each call, and
/// every stage of `EW`/`ES`/`JW`/`JS` draws its fixed count from that stage's
/// candidate pool (see [`generate_v3_stage_pools`]); both are drawn with `rng`
/// and shuffled with it. When the drawn prompts need fewer keystrokes than
/// [`BenchV3Part::minimum_keystrokes`], the last stage is topped up with its
/// unused candidates in random order. `PW` stays deterministic: the fixed-seed pseudo-words,
/// shuffled with a fixed seed per form.
pub fn generate_v3_parallel_versions(
    part: BenchV3Part,
    data: &DataCatalog,
    layout: &KeyboardLayout,
    geometry: &KeyboardGeometry,
    rng: &mut impl Rng,
) -> Vec<BenchV3Version> {
    generate_v3_parallel_versions_from_items(part, data.all_fixed_items(), layout, geometry, rng)
}

pub fn generate_v3_parallel_versions_from_items(
    part: BenchV3Part,
    items: &[DataItem],
    layout: &KeyboardLayout,
    geometry: &KeyboardGeometry,
    rng: &mut impl Rng,
) -> Vec<BenchV3Version> {
    let pools = stage_pools(part, items, layout, geometry);
    (1..=PARALLEL_VERSION_COUNT)
        .map(|parallel_index| build_version(part, parallel_index, &pools, rng))
        .collect()
}

/// A stage's candidate pool and the number of prompts drawn from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BenchV3StagePool {
    pub kind: BenchV3StageKind,
    /// Prompts drawn from `candidates` in each form. The last stage of a part
    /// may receive more, topped up from its unused candidates until the part
    /// reaches [`BenchV3Part::minimum_keystrokes`].
    pub count: usize,
    /// The deterministic candidates. For `W` these are every core English
    /// word; for `EW`/`ES`/`JW`/`JS` the first `min(matching rows, 4 × count)`
    /// rows in SHA-256 order; for `PW` the fixed pseudo-words.
    pub candidates: Vec<BenchPrompt>,
}

/// The candidate pools of `part`, in stage order (short to long).
pub fn generate_v3_stage_pools(part: BenchV3Part, data: &DataCatalog, layout: &KeyboardLayout, geometry: &KeyboardGeometry) -> Vec<BenchV3StagePool> {
    generate_v3_stage_pools_from_items(part, data.all_fixed_items(), layout, geometry)
}

pub fn generate_v3_stage_pools_from_items(
    part: BenchV3Part,
    items: &[DataItem],
    layout: &KeyboardLayout,
    geometry: &KeyboardGeometry,
) -> Vec<BenchV3StagePool> {
    stage_pools(part, items, layout, geometry)
}

/// Each scored English stage's pool holds up to this many times its prompt
/// count. Japanese stages use every matching core row instead.
const POOL_FACTOR: usize = 4;

fn stage_pools(part: BenchV3Part, items: &[DataItem], layout: &KeyboardLayout, geometry: &KeyboardGeometry) -> Vec<BenchV3StagePool> {
    match part {
        BenchV3Part::W => vec![warmup_pool(items)],
        BenchV3Part::EW => vec![
            english_words(items, BenchV3StageKind::Ew3To5, 3, Some(5), EW_COUNTS[0]),
            english_words(items, BenchV3StageKind::Ew6To8, 6, Some(8), EW_COUNTS[1]),
            english_words(items, BenchV3StageKind::Ew9OrMore, 9, None, EW_COUNTS[2]),
        ],
        BenchV3Part::ES => vec![english_sentences(items)],
        BenchV3Part::JW => vec![
            japanese_rows(items, BenchV3StageKind::JwWord2To4, DataKind::JapaneseWord, 2, 4, JW_COUNTS[0]),
            japanese_rows(items, BenchV3StageKind::JwWord5To8, DataKind::JapaneseWord, 5, 8, JW_COUNTS[1]),
            japanese_rows(items, BenchV3StageKind::JwPhrase6To10, DataKind::JapanesePhrase, 6, 10, JW_COUNTS[2]),
            japanese_rows(items, BenchV3StageKind::JwPhrase11To15, DataKind::JapanesePhrase, 11, 15, JW_COUNTS[3]),
        ],
        BenchV3Part::JS => vec![japanese_sentences(items)],
        BenchV3Part::PW => {
            let candidates = pseudowords(items, layout, geometry);
            vec![BenchV3StagePool {
                kind: BenchV3StageKind::Pseudoword,
                count: candidates.len(),
                candidates,
            }]
        }
    }
}

fn pool_size(matching: usize, count: usize) -> usize {
    matching.min(POOL_FACTOR * count)
}

fn warmup_pool(items: &[DataItem]) -> BenchV3StagePool {
    let rows = core_rows(items, DataKind::EnglishWord).collect::<Vec<_>>();
    let size = rows.len();
    BenchV3StagePool {
        kind: BenchV3StageKind::Warmup,
        count: W_COUNT,
        candidates: select_english_by_sha(rows, size).into_iter().map(english_prompt).collect(),
    }
}

fn english_pool(kind: BenchV3StageKind, rows: Vec<&DataItem>, count: usize) -> BenchV3StagePool {
    let size = pool_size(rows.len(), count);
    BenchV3StagePool {
        kind,
        count,
        candidates: select_english_by_sha(rows, size).into_iter().map(english_prompt).collect(),
    }
}

fn japanese_pool(kind: BenchV3StageKind, rows: Vec<&DataItem>, count: usize) -> BenchV3StagePool {
    let size = rows.len();
    BenchV3StagePool {
        kind,
        count,
        candidates: select_japanese_by_sha(rows, size).into_iter().filter_map(japanese_prompt).collect(),
    }
}

fn english_words(items: &[DataItem], kind: BenchV3StageKind, minimum: usize, maximum: Option<usize>, count: usize) -> BenchV3StagePool {
    let rows = core_rows(items, DataKind::EnglishWord)
        .filter(|row| {
            let length = row.text.chars().count();
            length >= minimum && maximum.is_none_or(|maximum| length <= maximum)
        })
        .collect();
    english_pool(kind, rows, count)
}

fn english_sentences(items: &[DataItem]) -> BenchV3StagePool {
    let rows = core_rows(items, DataKind::EnglishSentence)
        .filter(|row| (30..=90).contains(&row.text.chars().count()))
        .collect();
    english_pool(BenchV3StageKind::EnglishSentence, rows, ES_COUNT)
}

fn japanese_rows(items: &[DataItem], kind: BenchV3StageKind, data_kind: DataKind, minimum: usize, maximum: usize, count: usize) -> BenchV3StagePool {
    let rows = core_rows(items, data_kind)
        .filter(|row| {
            row.reading
                .as_deref()
                .is_some_and(|reading| (minimum..=maximum).contains(&reading.chars().count()))
        })
        .collect();
    japanese_pool(kind, rows, count)
}

fn japanese_sentences(items: &[DataItem]) -> BenchV3StagePool {
    // Rows without a reading cannot become prompts, so they do not count
    // towards the pool size either.
    let rows = core_rows(items, DataKind::JapaneseSentence).filter(|row| row.reading.is_some()).collect();
    japanese_pool(BenchV3StageKind::JapaneseSentence, rows, JS_COUNT)
}

fn pseudowords(items: &[DataItem], layout: &KeyboardLayout, geometry: &KeyboardGeometry) -> Vec<BenchPrompt> {
    let model = markov_model_from_core_items(items);
    let class_shares = source_class_shares(&model.source_words, layout, geometry);
    let mut rng = StdRng::seed_from_u64(0xB3EC_3000_D15C_A11E);
    let candidates = generate_candidates(&model, layout, geometry, &Default::default(), &mut rng);
    select_pseudowords(candidates, &model.character_shares, &class_shares)
}

/// The fewest keystrokes that complete `prompt`: the target's characters for
/// English, and the shortest romaji spelling of every mora for Japanese.
fn prompt_keystrokes(prompt: &BenchPrompt) -> usize {
    prompt.reading.as_deref().map_or_else(
        || prompt.target.chars().count(),
        |reading| {
            RomajiJudge::new(reading)
                .spelling_variants()
                .into_iter()
                .map(|(_, variants)| variants.into_iter().map(|variant| variant.chars().count()).min().unwrap_or(0))
                .sum()
        },
    )
}

fn core_rows(items: &[DataItem], kind: DataKind) -> impl Iterator<Item = &DataItem> {
    items.iter().filter(move |row| row.kind == kind && row.tier == Tier::Core)
}

fn english_prompt(row: &DataItem) -> BenchPrompt {
    BenchPrompt {
        text: row.text.clone(),
        reading: None,
        target: row.text.clone(),
    }
}

fn build_version(part: BenchV3Part, parallel_index: u8, pools: &[BenchV3StagePool], rng: &mut impl Rng) -> BenchV3Version {
    let mut prompts = Vec::new();
    let mut stages = Vec::with_capacity(pools.len());
    // Unused candidates of the last stage, in random order, for topping up.
    let mut spare = Vec::new();
    for (stage_index, pool) in pools.iter().enumerate() {
        let stage_prompts = if part == BenchV3Part::PW {
            let mut stage_prompts = pool.candidates.clone();
            let seed = 0xB3EC_3000_D15C_A11Eu64 ^ (part.seed_tag() << 32) ^ ((stage_index as u64) << 16) ^ u64::from(parallel_index);
            stage_prompts.shuffle(&mut StdRng::seed_from_u64(seed));
            stage_prompts
        } else {
            // A random permutation of the pool: its first `count` entries are
            // a uniform draw without replacement, already in random order, and
            // the rest stay in random order for the top-up below.
            let mut order = (0..pool.candidates.len()).collect::<Vec<_>>();
            order.shuffle(rng);
            let rest = order.split_off(pool.count.min(order.len()));
            if stage_index + 1 == pools.len() {
                spare = rest;
            }
            order.into_iter().map(|index| pool.candidates[index].clone()).collect()
        };
        let start = prompts.len();
        prompts.extend(stage_prompts);
        stages.push(BenchV3Stage {
            kind: pool.kind,
            start,
            end: prompts.len(),
        });
    }
    // Keep the 50 % keystroke margin on every draw: when the drawn prompts
    // fall short, append unused candidates of the last stage one by one.
    // Redrawing until the total is reached would favour long candidates.
    if let (Some(last_pool), Some(last_stage)) = (pools.last(), stages.last_mut()) {
        let mut keystrokes = prompts.iter().map(prompt_keystrokes).sum::<usize>();
        for index in spare {
            if keystrokes >= part.minimum_keystrokes() {
                break;
            }
            let prompt = last_pool.candidates[index].clone();
            keystrokes += prompt_keystrokes(&prompt);
            prompts.push(prompt);
        }
        last_stage.end = prompts.len();
    }
    BenchV3Version {
        id: format!("{BENCH_V3_SERIES}/{}/{parallel_index:02}", part.as_str()),
        part,
        parallel_index,
        duration_seconds: part.duration_seconds(),
        item_timeout_seconds: 0,
        error_mode: ErrorMode::Stop,
        preview_items: 1,
        prompts,
        stages,
    }
}
