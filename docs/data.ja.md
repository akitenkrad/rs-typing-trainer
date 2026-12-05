[English](data.md) | **日本語**

# 出題データ

rs-typing-trainer は，決定的に生成した11種類の gzip 圧縮 TSV と，和文と長文の出典である青空文庫の作品表を同梱します．`include_bytes!` で組み込み，起動時に1回だけ展開してキャッシュします．入力の SHA-256，生成日，フィルタ条件，出力の SHA-256，lindera と辞書の版は [`data/manifest.toml`](../data/manifest.toml) に記録しています．著作権表示と出典は [`data/NOTICE`](../data/NOTICE) にあります．

パブリックドメインの東雲フォント0.9.11も，12ドットと16ドットで同梱します．どちらも JIS X 0208 の全角6,879字，印字可能な ASCII 95字，JIS X 0201 の半角カナ63字を Unicode コードポイントで引けます．`data/NOTICE` には，UTF-8 に変換した `LICENSE` と `AUTHORS` の全文，配布元 URL を収録しています．

## 同梱ファイル

| ファイル | 行数 | 列 |
|---|---:|---|
| `data/en_words.tsv.gz` | 20,000 | `word`，`rank`，`tier` |
| `data/ja_words.tsv.gz` | 11,995 | `surface`，`reading`，`rank`，`tier` |
| `data/en_phrases.tsv.gz` | 9,069 | `text`，`tatoeba_id`，`tier` |
| `data/ja_phrases.tsv.gz` | 1,989 | `surface`，`reading`，`rank`，`tier` |
| `data/en_sentences.tsv.gz` | 19,705 | `text`，`tatoeba_id`，`tier` |
| `data/ja_sentences.tsv.gz` | 7,394 | `text`，`reading`，`source_id`，`author`，`tier` |
| `data/ja_passages.tsv.gz` | 2,204 | `text`，`reading`，`source_id`，`author`，`tier` |
| `data/ja_gen_sentences.tsv.gz` | 6,973 | `text`，`reading`，`setting_id`，`tier` |
| `data/ja_gen_phrases.tsv.gz` | 2,577 | `surface`，`reading`，`setting_id`，`tier` |
| `data/ja_gen_passages.tsv.gz` | 700 | `text`，`reading`，`setting_id`，`tier` |
| `data/gen_settings.tsv.gz` | 700 | `setting_id`，`genre`，`genre_en`，`register`，`narrator`，`scene`，`topic` |
| `data/aozora_works.tsv.gz` | 526 | `source_id`，`author`，`title` |
| `data/font/shinonome12.bin.gz` | 7,037字形 | 固定長バイナリレコード |
| `data/font/shinonome16.bin.gz` | 7,037字形 | 固定長バイナリレコード |

展開後のフォントは，20バイトのヘッダから始まります．内容は `SHNFONT\0`，形式版，ドットの高さ，半角・全角のピクセル幅，リトルエンディアンの字形数，予約4バイトです．続く固定長レコードはコードポイント順で，Unicode の `u32`，幅1バイト，高さ分の `u16` 行をすべてリトルエンディアンで格納します．x 座標の画素は `15-x` ビットです．gzip の時刻は0です．圧縮後の大きさは，12ドットが113,046バイト，16ドットが150,545バイトです．

読みは，ひらがなと各データで定めた約物からなり，句の読みには `！` と `？` も使えます．長音記号は，出題文の表記にも長音記号がある場合だけ現れます．青空文庫の日本語短文と長文の出典 ID は，`tools/gen-data/sources/aozora_selection.tsv` にある6桁の作品 ID で，生成文は代わりに `setting_id` を持ちます．`data/aozora_works.tsv.gz` は，同梱の青空文庫短文が引く作品だけを作品 ID 順に並べ，作者名と作品名を持たせた表です．練習画面はこの表，生成設定，Tatoeba の文番号を使って短文の出典を表示します（[遊び方](gameplay.ja.md#プレイ画面の配置)）．`tier=core` は英単語2,000語，英語句1,886件，英文2,068文，人手で点検した日本語の単語561語，日本語句2,085件（書き下ろし1,989件と生成文96件），日本語短文737件（青空文庫537件と生成文200件），生成長文20件です．それ以外（青空文庫の長文2,204件を含む）は `tier=ext` です．

## 出典とライセンス

- 英単語の頻度は，パブリックドメインの英語書籍30冊と Tatoeba の CC0 英文を合わせて数えています．SCOWL のレベル60までを使い，英米綴りに絞っています．SCOWL の著作権表示と許諾文の全文は `data/NOTICE` に残しています．
- 日本語の単語・短文・長文は，著作権の切れた日本語作品560編から作っています．各作品の作品名，著者名，入力者名は `data/NOTICE` に残しています．
- 日本語の読みには lindera 6.2.0 と，組み込みの IPADIC `mecab-ipadic-2.7.0-20250920` 辞書を使っています．NAIST の許諾文と無保証条項，ICOT 条項を含む全文を `data/NOTICE` に残しています．
- 英語句と英語短文は Tatoeba の CC0 英文エクスポートから選んでいます．CC0 に表示義務はありませんが，`tatoeba.org` を出典として記載しています．
- 日本語句はこのプロジェクトのための書き下ろしで，リポジトリと同じライセンスです．
- 生成した日本語の短文・句・長文は Anthropic Claude でこのプロジェクトのために書き，リポジトリと同じライセンスで提供します．
- 大きな出題文字の字形は，`http://openlab.ring.gr.jp/efont/shinonome/` の東雲フォント0.9.11です．配布物はフォントデータ・文書・スクリプトをパブリックドメインとして提供しています．条件と作者一覧の全文は `data/NOTICE` にあります．

パブリックドメインの扱いは法域によって異なる場合があります．異なる保護期間の地域で配布する場合は，原作品の状態を確認してください．

## 加工手順

英語書籍は `START OF` と `END OF` の行で本文を切り出し，配布用の前後部分を除きます．ASCII 英字を大文字・小文字を区別せずに数え，指定した SCOWL 語表との共通部分を取り，`tools/gen-data/blocklist_en.txt` を適用して頻度順に並べます．

日本語アーカイブは Shift_JIS から変換します．題名・著者，凡例，注記，ルビ記号，底本以降を本文から除きますが，ルビの親文字と読みは照合用に保持します．IPADIC の名詞，独立した動詞・形容詞，副詞を原形ごとに数えます．原形をもう一度解析し，各形態素の `reading` 列をつないで単語の読みを求めます．

短文候補は15〜45文字で，かぎ括弧の対応が取れ，指定した日本語文字と約物だけからなる文です．読みには IPADIC の `pronunciation` 列ではなく `reading` 列を使います．助詞の「は」「へ」「を」は表記を保ち，ルビ付きの位置ではルビを優先します．読みが `*` の未知語を含む候補は除外します．点検ファイルと override ファイルで人手修正を記録します．

日本語の長文は，1つの段落（青空文庫の本文の1行）の中で連続する3〜5文をつないだものです．各文は上の短文の条件を満たす必要があり，短文の override もそのまま適用します．除外された文や条件を満たさない文，段落の終わりで長文は切れます．使える文の連なりをほぼ同じ大きさの3〜5文の塊に分け，本文と読みをそれぞれ区切りなしで連結します．160文字を超える塊は末尾の文を落として収め，3文を下回る場合は捨てます．1作品から最大8件を，固定の種と FNV-1a で選びます．重複を除き，作品 ID と本文中の位置の順に並べます．使う作品は `data/aozora_works.tsv.gz` にあるものだけです．生成ツールは `--passages-only` でこのファイルだけを書きます（`tools/gen-data/README.md` を参照）．

CC0 の英語句は10〜29文字，英文は30〜90文字の印字可能 ASCII に絞り，重複と除外語を含む行を落とし，条件を満たすすべての行を収録します．文全体が引用符で囲まれた1個以上の会話だけからなる場合は，判定の前に外側の引用符を除き，各部分の前後を詰めて半角空白1個でつなぎます．表示が重複する場合は，先に現れた Tatoeba ID を残します．

日本語句の原本は `tools/gen-data/phrases/ja_phrases.tsv` です．表示と読みは重複不可，読みは6〜20字のひらがな・長音記号・`！`・`？` とし，表示に半角英数字・空白・句読点を許しません．読みの短い順に順位を付け，同じ字数では原本順を保ち，すべて `tier=core` とします．IPADIC との照合結果は，原本を変えずに `tools/gen-data/target/regen-out/ja_phrases_mismatch.tsv` へ書きます．日本語短文は1作品あたり最大15文です．安定したマップ，決定的な同順位処理，FNV-1a 順により再生成結果を固定します．

生成した日本語データは，`gen_settings.tsv.gz` の設定ごとに LLM が書き，自動の形式・重複検査と人による抜き取り確認を通したものです．読みには LLM が書いた読みを使います．IPADIC と異なる箇所は同梱前に個別に判定しています．データ別の条件に従い，同一の行と，文字3-gram の Jaccard 係数が0.5以上の近い行を除外します．

## 固定データと日替わり出題

データ API には，ベンチマーク用の固定された全件と，練習用の日替わり出題の2つの入口があります．日替わり出題は，まず `include` / `only` を母集団へ適用し，ローカル日付 `YYYY-MM-DD` と DB の `meta` 表に初回だけ保存する32バイトの乱数の塩から決定的に選びます．

通常は頻度上位の核65%と裾野35%です．誤った項目は，最後の誤りから1・3・7・14日後に全体の最大10%まで戻します．短文は `item_exposure.count = 0` を優先し，その後は出題回数の少ない順です．水曜は数字・記号を含む文，金曜は日本語の1人の作家，日曜は裾野50%を優先します．現在のテーマはタイトルとモード選択に表示します．

日本語の単語・短文・長文で読みが違う場合は `Ctrl+R`（または `F2`．macOS の既定では `F2` に `fn` が要ります）を押します．その項目を飛ばし，次回以降は除外します．報告は設定した DB と同じディレクトリの `reading_reports.tsv` に `日時<TAB>kind<TAB>text<TAB>reading` で追記します．履歴画面で `R` を押すと，報告の一覧を表示します．報告を選んで `E` または `Enter` を押すと，正しいひらがなの読みを入力できます．修正は DB と同じディレクトリの `reading_corrections.tsv` に `日時<TAB>kind<TAB>text<TAB>wrong_reading<TAB>correct_reading` で保存し，同じ `(kind, text, wrong_reading)` を保存し直すとその行を置き換えます．次に練習を始めるとき，日本語の単語・短文・長文の一致する読みを修正してから除外を当てるため，修正のきっかけになった報告ではその項目を除外しません．修正と除外はベンチマークには当てはめません．`D` で取り消すと，選んだ報告と修正の両方を消し，次に練習を始めたときから同梱または設定した元の読みで再び出題します．修正は手元だけに保存し，同梱データそのものは変えません．

## 再生成

生成器は本体と独立した Cargo プロジェクトです．必要なら入力一式を取得し，リポジトリのルートで次を実行します．

```sh
tools/gen-data/sources/fetch.sh /path/to/p4in
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --input /path/to/p4in --extra-aozora /path/to/extra/aozora --out data/
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --bundle-generated tools/gen-data/generated --out data/
cargo run --release --manifest-path tools/gen-data/Cargo.toml -- \
  --font-source /path/to/p4in/shinonome/shinonome-0.9.11 --out data/font \
  --font-notice data/NOTICE --font-manifest data/manifest.toml
```

フォントのコマンドは2番目に実行します．データのコマンドは `data/NOTICE` と `data/manifest.toml` を作り直し，フォントのコマンドがフォントの NOTICE，入力の SHA-256（配布物と，そこから読む各ファイル），フォントの出力を書き戻します．`fetch.sh` は配布物を SHA-256 `95663c95c92ba5765f63ccbdf033eb93b707be01812a989c548db943479c838f` と照合し，展開先の隣に配布物があればフォントのコマンドも同じ照合をします．両方のコマンドを2回実行しても `data/` は変わりません．

フォントファイルの形式，辞書キャッシュ，点検ファイル，override の形式，決定的な生成日の扱いは [`tools/gen-data/README.md`](../tools/gen-data/README.md) にあります．

## 利用者ファイル

設定で指定した単語・短文ファイルは，対応する同梱カテゴリだけを置き換えます．句ファイルは同梱の句へ追加し，重複時は同梱側を残します．英語の単語・句・短文ファイルは，空でない1行を1問として読みます．日本語ファイルはタブ区切りの2列です．

```text
text<TAB>reading
```

`#` で始まる行と空行は無視します．日本語の読みは，ローマ字判定器で入力できる必要があります．
