# 別 PC 導入・AI エージェント向け完全セットアップ手順書（SETUP_FOR_AI.md）

このドキュメントは、**別の Windows 11 PC 上で AI エージェント（または開発者）が `zellij-vertical-tabs` プラグインを取り込み、Zellij 本体設定（`config.kdl`）およびデスクトップアプリショートカットまで含めて再現セットアップするための完全手順書**です。

> **別 PC の AI への指示用プロンプト例**：
> 「このリポジトリの `SETUP_FOR_AI.md` を読んで、この PC の Windows ユーザー環境に合わせてビルド・配置・`config.kdl` 設定・ショートカット設定まで一通りセットアップして」

---

## 0. このセットアップで実現する構成

1. **常時表示の垂直タブバープラグイン（`vertical-tabs.wasm`）**
   * 最上段コントロールバー：`[|<]`（7 列折りたたみ）／`[>|]`（展開）、`[-]` / `[+]`（全タブ共通 5% グリッド幅同期）
   * `[ + New ]` / `[ v ]` プロファイル選択プルダウン（PowerShell / WSL / CMD 等、現在タブの CWD を継承せず各シェルのホームディレクトリで起動）
   * ダブルクリック（または右クリック）による日本語 IME 対応インラインタブ名リネーム
   * **休止タブ復元（方式 B-2）**：OS 再起動や完全終了後、前回開いていたタブを `─ Saved (N) ─` 配下に省メモリな休止タブとして復元し、クリックで元の作業フォルダ・プロファイル・タブ名で再開
2. **作業中プロセス丸ごと維持・即復帰する常駐セッション運用（`main` セッション固定）**
   * ウィンドウを `×` で閉じてもセッションがデタッチされて裏で生存し、次に Zellij を開くと **`agy` や実行中コマンド・エディタ・画面状態すべてそのまま** 即復帰する
   * OS 再起動や完全終了でセッションが消えた時だけ、休止タブから省メモリで作業再開できる「ハイブリッド運用」

---

## 1. 前提環境の確認

対象環境：**Windows 11 / Zellij v0.46.1**

以下を PowerShell で確認する（不足していれば導入する）：

```powershell
# 1. Zellij 本体バージョン確認（v0.46.1 推奨。Cargo.toml の zellij-tile = "0.46.1" と一致）
& "$env:LOCALAPPDATA\Zellij\zellij.exe" --version

# 2. Rust / Cargo および wasm32-wasip1 ターゲット確認
rustc --version
cargo --version
rustup target list --installed | Select-String "wasm32-wasip1"
```

`wasm32-wasip1` が未導入の場合は追加する：

```powershell
rustup target add wasm32-wasip1
```

> **注意**：`zellij.exe` のインストール先が異なる場合は、`Get-Command zellij` や実際の配置パスを確認して以降の手順のパスを読み替えること。

---

## 2. テスト・ビルド・基本配置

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

## 3. 【最重要】レイアウト内のユーザー固有パスをこの PC 用に差し替える

リポジトリ内の `vertical-tabs.kdl` には開発環境時のパス（`C:/Users/pjwqd/...`）が記載されている。  
**別 PC（Windows ユーザー名が異なる環境）では、配置先の `vertical-tabs.kdl` のプラグインパスを必ずその PC の実パスへ書き換えること。**

### パス記法の絶対ルール（Zellij 0.46.1 Windows 仕様）
* **必ず `file:C:/Users/<ユーザー名>/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm` の形式にすること**
  * 区切りはバックスラッシュ `\` ではなくスラッシュ `/`
  * `file:` の直後に `/` を重ねない（**`file:///C:/...` や `file:/C:/...` は NG** — `zellij-utils 0.46.1` の `RunPluginLocation::parse` が先頭 `/` を残してしまい Windows で読み込み失敗する）

### PowerShell での自動書き換えコマンド（推奨）

```powershell
$layoutPath = "$env:APPDATA\Zellij\config\layouts\vertical-tabs.kdl"
$pluginLoc  = "file:" + ("$env:APPDATA\Zellij\data\plugins\vertical-tabs.wasm" -replace '\\', '/')

$content = Get-Content -LiteralPath $layoutPath -Raw -Encoding UTF8
$updated = [regex]::Replace(
    $content,
    'file:[^"]+vertical-tabs\.wasm',
    [System.Text.RegularExpressions.MatchEvaluator]{ param($m) $pluginLoc }
)
[System.IO.File]::WriteAllText($layoutPath, $updated, [System.Text.UTF8Encoding]::new($false))

# 置換結果を確認（role "slim" と role "main" の 2 箇所が現在のユーザー名になっていること）
Select-String -LiteralPath $layoutPath -Pattern 'vertical-tabs\.wasm'
```

> **補足**：
> * もしリポジトリ側の `vertical-tabs.kdl` や `src/main.rs` 内のフォールバック定数 `DEFAULT_PLUGIN_LOCATION` もこの PC 用に合わせておく場合は、`src/main.rs` 変更後に再度 `deploy.ps1 -Build` を実行する（ただし `vertical-tabs.kdl` の `plugin location="..."` が正しければ実行時は `get_pane_info().plugin_url` から自動取得されるため、配置先 `vertical-tabs.kdl` の書き換えのみで通常は動作する）。
> * プロファイル（`profile_1`, `profile_2`, ...）やオプションをカスタマイズしたい場合は、配置先（またはリポジトリ）の `vertical-tabs.kdl` 内 `role "main"` ブロックを編集する（セクション 8 参照）。

---

## 4. `%APPDATA%\Zellij\config\config.kdl` の設定

### 4-1. 事前バックアップ
編集前に必ず既存 `config.kdl` を退避する（存在しない場合は先に `& "$env:LOCALAPPDATA\Zellij\zellij.exe" setup --dump-config > "$env:APPDATA\Zellij\config\config.kdl"` 等で生成する）：

```powershell
$cfgDir = "$env:APPDATA\Zellij\config"
$backupDir = Join-Path $cfgDir ("old\" + (Get-Date -Format "yyyyMMdd"))
New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
Copy-Item -LiteralPath "$cfgDir\config.kdl" -Destination "$backupDir\config.kdl" -Force
```

### 4-2. 設定すべき項目
`%APPDATA%\Zellij\config\config.kdl` で以下を有効化する（コメントアウトされている該当行の `//` を外して値を設定するか、ファイル内の該当箇所へ追記する）：

```kdl
// 1. 既定シェル（Windows 環境で PowerShell を既定にする場合）
default_shell "powershell.exe"

// 2. 常時表示垂直タブレイアウトをデフォルトにする（必須）
default_layout "vertical-tabs"

// 3. 固定セッション名と自動再アタッチ（CLI から zellij 起動時の直前作業復帰用）
session_name "main"
attach_to_session true
```

#### 併せて確認すべき安全設定（任意・推奨）
* `on_force_close`：デフォルトは `"detach"`。ウィンドウを `×` で閉じた時に裏でセッションを生かすため、**`"quit"` にはしないこと**（コメントアウトのままで OK）。
* `on_quit`：デフォルトは `"ask_quit"`（`Ctrl+q` 押下時に Quit が初期選択）。誤って `Ctrl+q` でセッションごと終了してしまうのを防ぎたい場合は以下を設定すると安全：
  ```kdl
  on_quit "ask_detach"
  // または確認なしで常にデタッチしたい場合:
  // on_quit "detach"
  ```

### 4-3. 構文検証（必須）
編集後、必ず実コマンドで KDL 構文エラーが無いことを確認する：

```powershell
& "$env:LOCALAPPDATA\Zellij\zellij.exe" setup --check
```
出力に **`[CONFIG FILE]: Well defined.`** が含まれることを確認する。

---

## 5. 【最重要】Windows デスクトップアプリ（`zellij-terminal.exe`）ショートカット設定

### なぜこの設定が必須なのか（Zellij v0.46.1 実機確認済みの仕様）
Windows デスクトップ版のアプリショートカットが起動する **`zellij-terminal.exe`**（`zellij.exe terminal` の GUI ランチャー）は、**引数なしで起動すると `config.kdl` の `session_name` / `attach_to_session` を参照せず、毎回ランダム名の新しいセッションを作成してしまう**。

その結果、ウィンドウを `×` で閉じて開き直すたびに：
* 前のセッション（起動中の `agy` や作業中プロセス）へ戻れず、別セッションが開いてしまう
* 古いセッションが裏でデタッチされたまま無限に溜まり続け、メモリを消費し続ける

### 解決策：ショートカットの引数に `-c main` を付与する
`zellij-terminal.exe` に **`-c main`**（`--create main`：`main` セッションが生きていればそこへ即再接続、無ければ新規作成）を渡すことで、**ウィンドウを閉じて開き直すだけで直前の全タブ・実行中プロセス（`agy` 含む）へ 100% そのまま復帰**できるようになる。

### 書き換え対象（2 箇所両方を確認すること！）
Windows では **スタートメニュー** と **タスクバーのピン留め** は **別々の `.lnk` ファイル** である点に注意：

1. **スタートメニュー**：`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Zellij.lnk`
2. **タスクバーピン留め**（ピン留めしている場合）：`%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\` 配下の `*zellij*.lnk`
3. （デスクトップにもショートカットがある場合は `%USERPROFILE%\Desktop` / OneDrive デスクトップ配下も確認）

### PowerShell でのショートカット確認＆一括設定スニペット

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

## 6. 既存セッションの一掃＆完全再起動

Windows デスクトップ版の Zellij は、ウィンドウを `×` で閉じてもタスクトレイ常駐プロセスが残り、古い `config.kdl` や古い `.wasm` を保持し続ける。

初回導入時・`config.kdl` 変更時・プラグイン更新時は、**Zellij の外（通常の PowerShell / Windows Terminal）** から以下 1 行を実行して完全再起動する：

```powershell
& "$env:LOCALAPPDATA\Zellij\zellij.exe" delete-all-sessions --force --yes; Stop-Process -Name zellij -ErrorAction SilentlyContinue
```

> **注意**：Zellij の中から実行すると、その画面ごと即終了する。作業を区切ってから外の PowerShell で実行すること。

実行後、`list-sessions` が空（またはエラーなし・セッション 0 件）であることを確認してから、設定済みショートカットで Zellij を起動する。

---

## 7. 初回権限承認＆動作確認チェックリスト

Zellij 起動後、以下を順に確認する：

1. **初回権限承認**
   * 初回のみ左サイドバーに権限確認プロンプトが表示されるため、`y` を押して承認する（要求権限は `ReadApplicationState` と `ChangeApplicationState` の 2 つのみ）。
   * 承認後、左サイドバーは自動でフォーカス非奪取となり、右側ターミナルへフォーカスが移る。
2. **セッション固定＆即復帰の確認**
   * タブ内で `list-sessions` を確認し、**`main (current)` の 1 本だけ**になっていること：
     ```powershell
     & "$env:LOCALAPPDATA\Zellij\zellij.exe" list-sessions
     ```
   * タブ内で何らかの対話コマンド（例：`agy` や `cd` 後の画面出力）を開いた状態でウィンドウ `×` で閉じ、ショートカットから再度 Zellij を開く。
   * **直前の画面・実行中プロセスがそのまま瞬時に復帰し、`list-sessions` に新しいランダム名セッションが増えていないこと**を確認する。
3. **プラグイン主要機能の確認**
   * `[|<]` → 即座に 7 列スリムバーへ折りたたみ、直後に `[>|]` で元の幅へ一発展開できること
   * `[+]` / `[-]` で全タブのサイドバー幅が 1 列ズレなく同期すること
   * `[ + New ]` / `[ v ]` で新規タブを開くと、現在タブの CWD に引きずられず各シェルのホームディレクトリで開くこと
   * タブ行ダブルクリックで日本語 IME によるタブ名リネーム（`Enter` 確定 / `Esc` キャンセル）ができること
   * セッションを完全終了したあとの再起動で、前回開いていたタブが `─ Saved (N) ─` 配下の休止タブとして復元され、クリックで元のフォルダから再開できること

---

## 8. カスタマイズオプション一覧（`vertical-tabs.kdl`）

`%APPDATA%\Zellij\config\layouts\vertical-tabs.kdl` 内の `role "main"` プラグインブロックで以下を調整できる：

```kdl
plugin location="file:C:/Users/<ユーザー名>/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm" {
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
* **プラグイン改修後の反映**：`deploy.ps1 -Build` だけでは稼働中セッションの `.wasm` は切り替わらないため、改修反映時は手順 6 の完全再起動（または新規セッション起動）を行うこと。
