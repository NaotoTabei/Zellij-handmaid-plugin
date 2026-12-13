# 別 PC 導入・AI エージェント向け完全セットアップ手順書（SETUP_FOR_AI.md）

このドキュメントは、**別の Windows 11 PC 上で AI エージェント（または開発者）が `zellij-vertical-tabs` プラグインを取り込み、Zellij 本体設定（`config.kdl`）およびデスクトップアプリショートカットまで含めて再現セットアップするための完全手順書**です。

> **別 PC の AI への指示用プロンプト例**：
> * パターン A で組む場合：「`SETUP_FOR_AI.md` を読んで、この PC 環境向けに **パターン A（`-c main` でセッション維持）** で全部セットアップして」
> * パターン B で組む場合：「`SETUP_FOR_AI.md` を読んで、この PC 環境向けに **パターン B（休止タブでカレントディレクトリのみ省メモリ復帰）** で全部セットアップして」
>
> **AI への注意**：ユーザーからパターンの指定がない場合は、作業着手前（または Step 4 の前）に以下の **パターン A / パターン B のどちらで運用したいか** を確認すること。

---

## 0. 運用パターンの選択（パターン A vs パターン B）

共通で導入するプラグイン機能（`vertical-tabs.wasm`）：
* 最上段コントロールバー：`[|<]`（7 列折りたたみ）／`[>|]`（展開）、`[-]` / `[+]`（全タブ共通 5% グリッド幅同期＋通常最小幅の下に 16 列・12 列の 2 段階縮小）
* `[ + New ]` / `[ v ]` プロファイル選択プルダウン（PowerShell / WSL / CMD 等、現在タブの CWD を継承せず各シェルのホームディレクトリで起動）
* ダブルクリック（または右クリック）による日本語 IME 対応インラインタブ名リネーム
* マウスドラッグ＆ドロップによるタブ順の自由な入れ替え（ホイール切替順・`Saved` 保存順にも自動反映）
* 休止タブ自動保存・復元（`%APPDATA%\Zellij\config\layouts\vertical-tabs-state.kdl`）

そのうえで、**ウィンドウを `×` で閉じたあとの復帰挙動** を次の 2 パターンから選択する：

| 項目 | パターン A：セッション維持・作業中プロセス即復帰（`-c main`） | パターン B：省メモリ・休止タブからディレクトリのみ復帰（`-c main` なし） |
|---|---|---|
| **ウィンドウを閉じて開き直した時の挙動** | **`agy` や実行中コマンド・画面状態すべてそのまま即復帰**（OS 再起動／完全終了後のみ `Saved` 休止タブから復帰） | 真っさらな初期 1 タブで起動し、左サイドバーの `─ Saved (N) ─` から **クリックしたタブだけ元の作業フォルダ（CWD）で新規起動** |
| **必要な作業** | プラグイン導入 ＋ `config.kdl`（セッション固定設定）＋ **ショートカットに `-c main`** | プラグイン導入 ＋ `config.kdl`（`default_layout` と `on_force_close "quit"` のみ。**ショートカット変更不要**） |
| **裏のメモリ消費** | ウィンドウを閉じている間も、開いていたタブ（`agy` 等）分のメモリを消費し続ける | 閉じた後にセッションを残さず、開いた後もクリックしたタブだけ起動するため **超省メモリ** |
| **向いている使い方** | ウィンドウを頻繁に開閉しつつ `agy` や開発作業を途切れさせたくない場合 | 作業を区切ったらプロセスを落とし、次回は必要なワークスペースだけ軽く開き直したい場合 |

---

## 1. 前提環境の確認と Rust のインストール（共通）

対象環境：**Windows 11 / Zellij v0.46.1**

> **重要：Rust のインストールが必須**  
> 本リポジトリにはビルド済み `.wasm` バイナリを同梱していないため、この PC 上でソースから WASM へビルドするにあたり **Rust ツールチェーン（`rustup` / `rustc` / `cargo`）および `wasm32-wasip1` ターゲットのインストールが必須** となる。

以下を PowerShell で確認する：

```powershell
# 1. zellij.exe の場所を自動解決（PATH または既定の %LOCALAPPDATA%\Zellij）＆バージョン確認
$zellijExe = (Get-Command zellij -ErrorAction SilentlyContinue).Source
if (-not $zellijExe) { $zellijExe = "$env:LOCALAPPDATA\Zellij\zellij.exe" }
if (-not (Test-Path -LiteralPath $zellijExe)) { throw "zellij.exe not found. Please install Zellij v0.46.1." }
& $zellijExe --version

# 2. Rust / Cargo および wasm32-wasip1 ターゲット確認
rustc --version
cargo --version
rustup target list --installed | Select-String "wasm32-wasip1"
```

### Rust が未インストールの場合の導入手順（Windows）
`rustc` / `cargo` / `rustup` が見つからない場合は、先に Rust をインストールする：

```powershell
# winget で rustup を導入（winget が使えない場合は https://rustup.rs/ から rustup-init.exe を実行）
winget install -e --id Rustlang.Rustup

# 導入直後に現在の PowerShell へ PATH を通す（または PowerShell を開き直す）
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

# WASM ビルド用ターゲットを追加（必須）
rustup target add wasm32-wasip1
```

Rust は導入済みで `wasm32-wasip1` だけ未導入の場合は次のみ実行する：

```powershell
rustup target add wasm32-wasip1
```

> **補足**：
> * 以降の手順で使う `& $zellijExe` は上記の解決済みパス（通常 `%LOCALAPPDATA%\Zellij\zellij.exe` または PATH 上の `zellij.exe`）を指す。`Cargo.toml` の `zellij-tile` バージョン（`0.46.1`）と Zellij 本体のバージョンが一致していること。
> * `cargo test`（Windows ホスト側ユニットテスト）の実行には MSVC リンカ（Visual Studio Build Tools の「C++ によるデスクトップ開発」）が必要な場合がある。リンカ未導入でも `cargo build --release --target wasm32-wasip1`（プラグイン本体のビルド）自体は `wasm32-wasip1` ターゲットのみで実行可能。

---

## 2. テスト・ビルド・基本配置（共通）

リポジトリルートで以下を実行する：

```powershell
# ユニットテスト実行（全件合格を確認）
cargo test

# WASM リリースビルド＋Zellij 配置先へのコピー
powershell -ExecutionPolicy Bypass -File .\deploy.ps1 -Build
```

`deploy.ps1` の既定配置先：
* プラグイン：`%APPDATA%\Zellij\data\plugins\vertical-tabs.wasm`
* レイアウト：`%APPDATA%\Zellij\config\layouts\vertical-tabs.kdl`

---

## 3. レイアウトのプラグインパス仕様（`deploy.ps1` が自動解決するため手動書き換え不要）

リポジトリ内の `vertical-tabs.kdl` には個人固有パスを含めず、汎用表記の `file:~/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm` を記載している。  
**Step 2 の `deploy.ps1` 実行時に、配置先（`%APPDATA%\Zellij\config\layouts\vertical-tabs.kdl`）のプラグインパスはその PC の実パス（スラッシュ統一の `file:C:/...` 形式）へ自動展開される** ため、別 PC でも手動のパス書き換えは不要。

### 補足（Zellij 0.46.1 Windows パス仕様）
* `deploy.ps1` を使わず手動で配置先 `vertical-tabs.kdl` を編集する場合、必ず **`file:C:/...` 形式**（スラッシュ `/`、`file:` 直後に `/` を重ねない）にすること（`file:///C:/...` は先頭 `/` が残り失敗、また未展開の `file:~/...` は Windows でバックスラッシュ混在展開になり権限キャッシュ・共有プラグイン同一性がズレるため `deploy.ps1` 経由の自動展開を推奨）。
* 既定以外のフォルダへ配置したい場合は `deploy.ps1 -Build -ZellijRoot "D:\custom\Zellij"` を実行すれば同様に自動展開される。
* プロファイル（`profile_1`, `profile_2`, ...）やオプションをカスタマイズしたい場合は、配置先の `vertical-tabs.kdl` 内 `role "main"` ブロックを編集する（セクション 8 参照）。

---

## 4. `%APPDATA%\Zellij\config\config.kdl` の設定（パターン別）

### 4-1. 事前バックアップ（共通）
編集前に必ず既存 `config.kdl` を退避する（存在しない場合は先に `& "$env:LOCALAPPDATA\Zellij\zellij.exe" setup --dump-config > "$env:APPDATA\Zellij\config\config.kdl"` 等で生成する）：

```powershell
$cfgDir = "$env:APPDATA\Zellij\config"
$backupDir = Join-Path $cfgDir ("old\" + (Get-Date -Format "yyyyMMdd"))
New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
Copy-Item -LiteralPath "$cfgDir\config.kdl" -Destination "$backupDir\config.kdl" -Force
```

### 4-2. 選択したパターンに応じた設定内容

#### 【パターン A】セッション維持・作業中プロセス即復帰（`-c main` 併用）
`config.kdl` で以下を有効化する：

```kdl
// 1. 既定シェル（Windows 環境で PowerShell を既定にする場合）
default_shell "powershell.exe"

// 2. 常時表示垂直タブレイアウトをデフォルトにする（必須）
default_layout "vertical-tabs"

// 3. 固定セッション名と自動再アタッチ（CLI から zellij 起動時の直前作業復帰用）
session_name "main"
attach_to_session true

// 4. 推奨（PC 再起動後の Saved 休止タブ保護）:
//    Zellij 標準の EXITED セッション復活が割り込んで垂直タブプラグインが欠落・リセットされるのを防ぐ
//    （普段のウィンドウ × 閉じでの main セッション維持・即復帰には影響しない）
session_serialization false

// 5. 任意・推奨: Ctrl+q 誤爆でのセッション消失を防ぐ場合
// on_quit "ask_detach"
```
* ※ `on_force_close` はデフォルト（`"detach"`）のまま維持し、`"quit"` にはしないこと。

#### 【パターン B】省メモリ・休止タブ（カレントディレクトリのみ）復帰（`-c main` なし）
`config.kdl` で以下を有効化する（**`session_name` と `attach_to_session` は設定しない**）：

```kdl
// 1. 既定シェル（Windows 環境で PowerShell を既定にする場合）
default_shell "powershell.exe"

// 2. 常時表示垂直タブレイアウトをデフォルトにする（必須）
default_layout "vertical-tabs"

// 3. 推奨（省メモリ徹底）: ウィンドウを閉じた時に裏セッションを自動終了してメモリ解放
//    ※未設定（デフォルト "detach"）のままだと、×で閉じるたびに古いランダム名セッションが
//      裏にゾンビ蓄積してメモリを消費し続けるため注意
on_force_close "quit"
```
* ※ `session_name` / `attach_to_session` がすでに有効化されている環境からパターン B へ戻す場合は、それらをコメントアウトする。
* ※ 休止タブの状態（`vertical-tabs-state.kdl`）は 2 秒タイマーおよびタブ／ペイン更新・`BeforeClose` で自動保存されているため、セッション終了後も次回起動時に `─ Saved (N) ─` から元の作業フォルダを復帰できる。

### 4-3. 構文検証（共通・必須）
編集後、必ず実コマンドで KDL 構文エラーが無いことを確認する：

```powershell
& "$env:LOCALAPPDATA\Zellij\zellij.exe" setup --check
```
出力に **`[CONFIG FILE]: Well defined.`** が含まれることを確認する。

---

## 5. Windows デスクトップアプリ（`zellij-terminal.exe`）ショートカット設定（パターン別）

### 【パターン B】を選んだ場合
* **ショートカットの変更は不要**（デフォルトの引数なし `zellij-terminal.exe` のままで OK）。
* ※ 以前に `-c main` を付けていた環境からパターン B へ切り替える場合のみ、ショートカットの引数から `-c main` を削除すること。
* そのまま **Step 6** へ進む。

### 【パターン A】を選んだ場合（必須！）

#### なぜこの設定が必須なのか（Zellij v0.46.1 実機確認済みの仕様）
Windows デスクトップ版のアプリショートカットが起動する **`zellij-terminal.exe`**（`zellij.exe terminal` の GUI ランチャー）は、**引数なしで起動すると `config.kdl` の `session_name` / `attach_to_session` を参照せず、毎回ランダム名の新しいセッションを作成してしまう**。

そのため、ショートカットの引数に **`-c main`**（`--create main`：`main` セッションが生きていればそこへ即再接続、無ければ新規作成）を明示的に渡す必要がある。

#### 書き換え対象（2 箇所両方を確認すること！）
Windows では **スタートメニュー** と **タスクバーのピン留め** は **別々の `.lnk` ファイル** である点に注意：

1. **スタートメニュー**：`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Zellij.lnk`
2. **タスクバーピン留め**（ピン留めしている場合）：`%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\` 配下の `*zellij*.lnk`
3. （デスクトップにもショートカットがある場合は `%USERPROFILE%\Desktop` / OneDrive デスクトップ配下も確認）

#### PowerShell でのショートカット確認＆一括設定スニペット

まず既存の Zellij ショートカットを一覧確認する：

```powershell
$searchDirs = @(
    "$env:APPDATA\Microsoft\Windows\Start Menu\Programs",
    "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar",
    "$env:USERPROFILE\Desktop"
) | Where-Object { Test-Path $_ }

$shell = New-Object -ComObject WScript.Shell
$links = Get-ChildItem -Path $searchDirs -Recurse -Filter "*zellij*.lnk" -ErrorAction SilentlyContinue
$links | ForEach-Object {
    $sc = $shell.CreateShortcut($_.FullName)
    [PSCustomObject]@{ Link = $_.FullName; Target = $sc.TargetPath; Args = $sc.Arguments }
} | Format-List
```

ユーザー承認のうえ、対象ショートカット（`TargetPath` が `zellij-terminal.exe` のもの）へ `-c main` を設定する：

```powershell
$shell = New-Object -ComObject WScript.Shell
foreach ($lnk in $links) {
    $sc = $shell.CreateShortcut($lnk.FullName)
    if ($sc.TargetPath -like "*zellij-terminal.exe") {
        $sc.Arguments = "-c main"
        $sc.Save()
        Write-Host "[OK] Updated shortcut: $($lnk.FullName) -> $($sc.TargetPath) $($sc.Arguments)"
    }
}
```

> **手動設定する場合**：タスクバーの Zellij アイコンを右クリック → 「Zellij」を右クリック → 「プロパティ」 → 「リンク先」の末尾に半角スペース＋`-c main` を追記する（例：`C:\Users\<ユーザー名>\AppData\Local\Zellij\zellij-terminal.exe -c main`）。

---

## 6. 既存セッションの一掃＆完全再起動（共通）

Windows デスクトップ版の Zellij は、ウィンドウを `×` で閉じてもタスクトレイ常駐プロセスが残り、古い `config.kdl` や古い `.wasm` を保持し続ける。

初回導入時・`config.kdl` 変更時・パターン切替時・プラグイン更新時は、**Zellij の外（通常の PowerShell / Windows Terminal）** から以下 1 行を実行して完全再起動する：

```powershell
& "$env:LOCALAPPDATA\Zellij\zellij.exe" delete-all-sessions --force --yes; Stop-Process -Name zellij -ErrorAction SilentlyContinue
```

> **注意**：Zellij の中から実行すると、その画面ごと即終了する。作業を区切ってから外の PowerShell で実行すること。

実行後、`list-sessions` が空（セッション 0 件）であることを確認してから、普段どおり Zellij を起動する。

---

## 7. 初回権限承認＆動作確認チェックリスト

Zellij 起動後、以下を順に確認する：

1. **初回権限承認（共通）**
   * 初回のみ左サイドバーに権限確認プロンプトが表示されるため、`y` を押して承認する（要求権限は `ReadApplicationState` と `ChangeApplicationState` の 2 つのみ）。
   * 承認後、左サイドバーは自動でフォーカス非奪取となり、右側ターミナルへフォーカスが移る。
2. **運用パターン別の復帰確認**
   * **パターン A の場合**：
     * `& "$env:LOCALAPPDATA\Zellij\zellij.exe" list-sessions` が **`main (current)` の 1 本だけ** であること。
     * タブ内で対話コマンド（例：`agy` 等）を起動した状態でウィンドウ `×` で閉じ、ショートカットから開き直したときに **直前の画面・実行中プロセスがそのまま瞬時に復帰** し、新しいランダム名セッションが増えないこと。
   * **パターン B の場合**：
     * 別タブを開いて `cd` で別ディレクトリへ移動し 2〜3 秒待ってからウィンドウ `×` で閉じ、再度 Zellij を開いたときに **初期 1 タブ＋`─ Saved (N) ─` 配下へ休止タブとして復活** し、クリックで元のディレクトリから起動すること。
     * `& "$env:LOCALAPPDATA\Zellij\zellij.exe" list-sessions` を確認し、古いセッションが裏に溜まり続けていないこと（もしデスクトップ GUI 経由で古いセッションが残る場合は、必要に応じて Step 6 のコマンドで適宜掃除する）。
3. **プラグイン主要機能の確認（共通）**
   * `[|<]` → 即座に 7 列スリムバーへ折りたたみ、直後に `[>|]` で直前の幅・縮小段階へ一発展開できること
   * `[+]` / `[-]` で全タブのサイドバー幅が 1 列ズレなく同期し、通常最小幅の下でも `[-]` で 16 列 → 12 列 → 7 列（格納）と段階縮小できること
   * `[ + New ]` / `[ v ]` で新規タブを開くと、現在タブの CWD に引きずられず各シェルのホームディレクトリで開くこと
   * タブ行ダブルクリックで日本語 IME によるタブ名リネーム（`Enter` 確定 / `Esc` キャンセル）ができること
   * タブ行を上下にドラッグ＆ドロップして順番を入れ替えられ、並び替え後のクリック切替も正しく動くこと

---

## 8. カスタマイズオプション一覧（`vertical-tabs.kdl`）

`%APPDATA%\Zellij\config\layouts\vertical-tabs.kdl` 内の `role "main"` プラグインブロックで以下を調整できる：

```kdl
plugin location="file:~/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm" {
    role "main"
    sidebar_width "24"
    wheel_mode "auto"

    // プロファイル定義: "表示名|コマンド" または "表示名|コマンド|引数1|引数2"
    profile_1 "PowerShell|powershell.exe"
    profile_2 "WSL (Ubuntu)|wsl.exe"
    profile_3 "CMD|cmd.exe"
    // profile_4 "PowerShell 7|pwsh.exe|-NoLogo"
    // profile_5 "WSL Debian|wsl.exe|-d|Debian"

    // 新規タブの初期作業ディレクトリ
    //   "home"（既定）: PowerShell/CMD は %USERPROFILE%、WSL は --cd ~
    //   "inherit"     : 現在アクティブなタブの CWD を継承
    //   任意パス      : 指定パスで固定起動（例: "C:/work"）
    // new_tab_cwd "home"

    // 休止タブの自動保存・復元（既定: "true"。"false" で無効化）
    // persist_tabs "true"

    // 休止タブの状態保存レイアウト名（既定: "vertical-tabs-state"）
    // 保存先: %APPDATA%\Zellij\config\layouts\<state_layout>.kdl
    // state_layout "vertical-tabs-state"
}
```

### 技術メモ（AI がトラブルシュートする際の注意点）
* **PowerShell 5.1 の `cd` 自動追跡**：Windows PowerShell 5.1 は `cd` しても Win32 プロセス CWD を更新しないため、`vertical-tabs.kdl` の初回タブおよび引数なし `powershell.exe` 起動時に `prompt` ラッパーで `[Environment]::CurrentDirectory` を自動同期している（状態保存時は自動除去）。
* **新権限の追加禁止**：Zellij 0.46.1 本体には `ZellijSharedPlugin` が未承認の新権限を追加要求した際に承認ダイアログが出ない既知制約があるため、本プラグインは既存の 2 権限（`ReadApplicationState`, `ChangeApplicationState`）のみを維持している。
* **プラグイン改修後の反映**：`deploy.ps1 -Build` だけでは稼働中セッションの `.wasm` は切り替わらないため、改修反映時は Step 6 の完全再起動（または新規セッション起動）を行うこと。
