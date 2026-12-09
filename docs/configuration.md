**English** | [日本語](configuration.ja.md)

# Configuration reference

Without `--config`, rs-typing-trainer reads the first existing file from `./config.toml` and `~/.config/rs-typing-trainer/config.toml`. If neither exists, the defaults below are used. Paths beginning with `~/` are expanded relative to the user's home directory. Command-line `--lang` overrides `general.lang`, and `--graphics MODE` overrides `display.graphics`.

Every supported key is listed here. “Unset” means that the application derives a value or uses bundled/default storage instead of reading a path. The `[game]`, `[characters]`, and `[metrics]` sections are v1 compatibility keys; use their v2 replacements for new files.

| Key | Type | Default | Description |
|---|---|---|---|
| `general.lang` | `en` / `ja` | `"en"` | Interface language. |
| `display.prompt_style` | `large` / `normal` | `"large"` | How the prompt is drawn. `large` uses image glyph tiles when terminal images are available, otherwise Shinonome bitmap glyphs (16-dot, or 12-dot when 16 does not fit), and falls back to normal text when neither fits; `normal` draws terminal-size text in a framed card with wider letter spacing. Also toggled with `Z` on the individual-training screen. The older `prompt_size` key is still read (`normal` → `normal`, anything else → `large`); saving from the app writes `prompt_style`. |
| `display.feedback` | `summary` / `detailed` | `"summary"` | Post-session coaching. `summary` shows the single clearest observation; `detailed` shows up to three. Insufficient evidence produces no invented value or message. |
| `display.graphics` | `auto` / `kitty` / `sixel` / `iterm2` / `off` | `"auto"` | Terminal image protocol. `auto` queries the terminal once at startup. An explicit protocol still requires a usable cell pixel size. Non-terminal stdio is always `off`; `auto` is also `off` inside tmux/screen because passthrough cannot be verified. See [Terminal graphics](graphics.md). |
| `display.big_font` | `biz-ud-gothic` / `shinonome` / font path | `"biz-ud-gothic"` | Font for image-rendered large prompt characters. `biz-ud-gothic` uses the bundled BIZ UD Gothic outlines; `shinonome` enlarges the bundled bitmap by an integer factor. Any other string is a TTF, OTF, or TTC path (face 0); `~/` is expanded relative to the home directory. An unreadable or invalid file falls back to BIZ UD Gothic and reports the reason on the settings screen. This setting has no effect when terminal images are unavailable. |
| `keyboard.layout` | string | `"qwerty"` | Practice layout; bundled or user-defined name. |
| `keyboard.input_layout` | string | `"same"` | OS input layout used for physical-key remapping. |
| `keyboard.geometry` | `ansi` / `jis` | `"ansi"` | Physical keyboard geometry. |
| `keyboard.show` | `full` / `dim` / `hidden` / `auto` | `"full"` | On-screen keyboard visibility and fading. |
| `keyboard.style` | `keycap` / `raised` / `plain` | `"keycap"` | Preferred appearance; automatically simplified when space is limited. |
| `keyboard.heatmap` | `off` / `errors` / `latency` | `"off"` | Default analysis heatmap. |
| `keyboard.finger_guide` | boolean | `true` | Show the coloured finger guide. |
| `keyboard.digit6_finger` | `left-index` / `right-index` | `"left-index"` | Finger assigned to the `6` key. |
| `session.duration_seconds` | integer | `60` | Normal session duration. |
| `session.item_timeout_seconds` | integer | `5` | Per-item limit for modes other than `sentence`, `phrase` and `endurance`; zero disables it. |
| `session.error_mode` | `stop` / `advance` | `"stop"` | Whether a mistype blocks progress or advances the cursor. |
| `session.preview_items` | integer | `1` | Look-ahead items, from 0 through 3. |
| `session.blind` | boolean | `false` | Hide typed progress until an item ends. |
| `session.retry_on_error` | boolean | `false` | Repeat a mistyped item once. |
| `session.result_input_delay_ms` | integer | `1500` | Ignore all press and repeat events for this many milliseconds after entering a just-played result or benchmark-summary screen. Zero disables the delay; values above 10000 are clamped to 10000. |
| `mode.kind` | mode name | `"random"` | Initial practice mode; the individual-training table writes the mode of the cell last started. |
| `mode.keys` | string | `"bmwvz"` | Selected characters for filtering or generation. |
| `mode.key_filter` | `include` / `only` | `"include"` | Prompt-filter interpretation. |
| `mode.base_keys` | string | `"home"` | Extra keys for `only`: `none`, `home`, or literal characters. |
| `mode.random.word_length` | integer | `3` | Pseudo-word length. |
| `mode.random.allow_repeat` | boolean | `true` | Permit a character to repeat within a pseudo-word. |
| `mode.random.allow_consecutive_same_word` | boolean | `false` | Permit the same pseudo-word twice in succession. |
| `mode.ngram.n` | integer | `2` | N-gram length. |
| `mode.ngram.source` | `pairs` / `corpus` | `"pairs"` | Cartesian pairs or corpus n-grams. |
| `mode.romaji.accept_apostrophe` | boolean | `true` | Accept `n'` for ん. |
| `mode.romaji.accept_xn` | boolean | `true` | Accept `xn` for ん. |
| `mode.sentence.lang` | `en` / `ja` | `"en"` | Sentence language. `L` on the individual-training table sets it with the practice language. |
| `mode.sentence.hide_typed` | boolean | `false` | Hide the completed sentence prefix. |
| `mode.phrase.lang` | `en` / `ja` | `"en"` | Phrase language. `L` on the individual-training table sets it with the practice language. |
| `mode.phrase.course` | `short` / `normal` / `long` / `mixed` | `"normal"` | Phrase-length course. Also cycled with `C` on the individual-training screen (Phrases column). |
| `data.words_en` | path | `—` | Replacement English-word TSV; unset uses bundled data. |
| `data.words_ja` | path | `—` | Replacement Japanese-word TSV. |
| `data.phrases_en` | path | `—` | Additional English-phrase TSV; bundled phrases remain available. |
| `data.phrases_ja` | path | `—` | Additional Japanese-phrase TSV; bundled phrases remain available. |
| `data.sentences_en` | path | `—` | Replacement English-sentence TSV. |
| `data.sentences_ja` | path | `—` | Replacement Japanese-sentence TSV. |
| `practice.daily_rotation` | boolean | `true` | Use deterministic daily decks. |
| `practice.core_ratio` | number | `0.65` | High-frequency share of a daily deck. |
| `practice.weekly_theme` | boolean | `true` | Enable weekday themes. |
| `practice.auto_difficulty` | boolean | `true` | Adjust the adaptive pacer and drill share from the median accuracy of the latest three adaptive sessions. |
| `bench.series` | `v2` / `v3` | `"v3"` | Benchmark series started with `B`. The default `v3` uses the six-part flow; set `v2` explicitly to use the previous four-part flow. |
| `analysis.pause_ms` | integer | `2000` | IKI gap treated as a pause. |
| `analysis.shrinkage_k` | number | `10.0` | Transition/key shrinkage strength. |
| `analysis.half_life_days` | number | `14.0` | Half-life for the recent transition model. |
| `analysis.min_transition_n` | integer | `5` | Minimum raw observations for a transition to be ranked as a high-cost candidate. |
| `analysis.spelling_suggestions` | boolean | `true` | Enable personalized romaji spelling suggestions. |
| `adaptive.error_weight` | number | `—` | Mistype cost in milliseconds; unset derives it from IKI. |
| `adaptive.drill_ratio` | number | `0.3` | Share of generated drills. |
| `adaptive.lang` | `en` / `ja` | `"en"` | Adaptive-practice language. `L` on the individual-training table sets it with the practice language. |
| `adaptive.max_share` | number | `0.4` | Maximum generated share for one focus transition. |
| `pacer.enabled` | boolean | `false` | Enable the pacer initially. Cells of the individual-training table set it themselves (on only in the speed row). |
| `pacer.ratio` | number | `1.07` | Multiplier applied to a benchmark or recent median. |
| `pacer.min_wpm` | number | `20.0` | Lower bound and no-history target. |
| `unlock.order` | `frequency` / `rows` | `"frequency"` | Order in which keys unlock. |
| `unlock.target_wpm` | number | `35.0` | Speed required by the unlock gate. |
| `gate.min_accuracy` | number | `0.0` | Accuracy gate; zero disables it. |
| `rhythm.review` | `every` / `stalls` / `off` | `"every"` | When the rhythm practice shows the review row of the last word (and the stall marks above running text): after every word, only after a word with a stall, or never. See [Rhythm practice](training.md#rhythm-practice). The metronome's `rhythm.bpm` and `rhythm.bell` of earlier versions are accepted and ignored. |
| `rhythm.live_stall` | boolean | `false` | Colour the cursor when 1.5 times the baseline interval has passed since the last keystroke inside a word. |
| `burst.words` | integer | `12` | Words per sprint, from 10 through 15. |
| `endurance.minutes` | integer | `4` | Endurance duration, from 3 through 5 minutes. |
| `menu.minutes` | integer | `15` | Practice-menu length: `10`, `15` or `20`; see [Practice menu](#practice-menu). |
| `menu.languages` | array of `en` / `ja` | `—` | Practice languages; unset follows the interface language. See [Practice menu](#practice-menu). |
| `drill.skill` | `normal` / `accuracy` / `speed` / `recovery` / `blind` / `anticipation` / `preview` / `overlap` / `spelling` / `reaction` / `weak` / `rhythm` / `burst` / `endurance` / `unlock` | `—` | Row of the individual-training table last started; unset follows `mode.kind`. See [Training modes](modes.md). |
| `drill.unit` | `char` / `ngram` / `word` / `phrase` / `sentence` / `passage` | `—` | Column of the individual-training table last started; unset follows `mode.kind`. |
| `drill.lang` | `en` / `ja` | `—` | Practice language of the individual-training table (`L`); unset follows the language of `mode.kind`. |
| `ui.animation_enabled` | boolean | `true` | Enable item slide animations. |
| `ui.animation_speed` | number | `1.0` | Animation speed multiplier. |
| `ui.theme` | `default` / `mono` / `neon` | `"default"` | Colour theme. |
| `ui.show_next_preview` | boolean | `true` | Show the next-item preview. |
| `storage.db_path` | path | `—` | Session database override. |
| `game.duration_seconds` | integer | `60` | v1 alias for `session.duration_seconds`. |
| `game.word_timeout_seconds` | integer | `5` | v1 alias for `session.item_timeout_seconds`. |
| `game.word_length` | integer | `3` | v1 alias for `mode.random.word_length`. |
| `characters.charset` | string | `"abcdefghijklmnopqrstuvwxyz"` | v1 alias used to populate `mode.keys`. |
| `characters.allow_repeat` | boolean | `true` | v1 alias for `mode.random.allow_repeat`. |
| `characters.allow_consecutive_same_word` | boolean | `false` | v1 alias for the random-mode setting. |
| `metrics.db_path` | path | `—` | v1 database-path alias; `storage.db_path` wins. |

Legacy session timing aliases are resolved independently for each key. An explicit `session` value takes precedence; otherwise the corresponding `game` value is used, falling back to the default when neither key is present.

## Practice menu

The `[menu]` section configures the [practice menu](training.md#practice-menu). Its keys are also in the table above and are described here in detail:

- `menu.minutes` — integer, default `15`. Menu length; only `10`, `15` and `20` are accepted, and any other value is a configuration error. Ten minutes drops primary B. No step runs longer than 5 minutes (3 for `sentence` and `endurance` steps), so twenty minutes keeps the check step at 3 minutes. Prescription steps run for the minutes of their catalog level, so the actual total can differ from this value (see [Steps and length](training.md#steps-and-length)).
- `menu.languages` — array of `en` / `ja`, default unset. The practice languages of the menu: `["en"]`, `["ja"]`, or both (`["en", "ja"]`), which mixes both languages in one menu. Unset follows the interface language (`general.lang`, or `--lang`); an unset value is not written out, so a written configuration reads back as following the interface language. An empty array, more than two entries or a repeated language is a configuration error. The settings screen's “Practice-menu language” chooses Same as display (unset), English, Japanese, or English + 日本語; it is independent of the interface language and of `adaptive.lang`.

```toml
[menu]
minutes = 15
languages = ["en", "ja"]
```

`menu.minutes` is changed only in the file. Choosing a practice-menu language on the settings screen and saving writes `languages` to the `[menu]` section (choosing “Same as display” removes the key). The steps of a menu override other keys (mode, pacer, gate, preview and so on) for one session at a time and never write them back.

The settings screen edits layout, input layout, geometry, keyboard visibility, keyboard appearance, prompt size, terminal graphics, language, practice-menu language, error mode, and result feedback while preserving comments and unrelated TOML keys. `bench.series` is changed only in the configuration file. See [Training modes](modes.md), [Training tools](training.md), and [Keyboard layouts](keyboard.md) for behavior behind these values.
