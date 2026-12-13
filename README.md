# zellij-vertical-tabs

Windows 11 上の **Zellij v0.46.1** 向けに作成した、Rust（`zellij-tile = "0.46.1"` / `ZellijSharedPlugin`）製の軽量「常時表示・垂直タブ＋プロファイル選択プルダウン」プラグインです。

> **別 PC への導入・AI エージェントにセットアップを任せる場合**：
> ビルド・ユーザー固有パスの差し替え・`config.kdl` 設定・デスクトップショートカット（`-c main`）設定・完全再起動・動作確認までをまとめた **[SETUP_FOR_AI.md](./SETUP_FOR_AI.md)** を参照（または AI に読み込ませて指示）してください。

## 主な機能

* **最上段コントロールバー（全タブ幅同期・多段階サイズ調整・折りたたみ）**
  * `[|<]`：7 列のスリムバーへ折りたたみ（展開時は `[>|]` で直前の幅・縮小段階へ 1 クリック復帰）
  * `[-]` / `[+]`：全タブ共通の 5% グリッドでサイドバー幅を一括縮小・拡大（別タブへ切り替えても幅を完全同期）
  * 通常展開の最小幅からさらに `[-]` を押すと、**16 列（中狭）→ 12 列（極狭）の 2 段階**を経てから 7 列スリムバー（`[|<]` 相当）へ格納（`[+]` で `12 列 → 16 列 → 通常展開 → 5% 拡大` へ段階復帰）
* **アクションバー（Windows Terminal 風 `[ + New ]` / `[ v ]`）**
  * `[ + New ]`：デフォルトプロファイル（既定: PowerShell）で新規タブを作成
  * `[ v ]`：プロファイル選択メニューを展開（既定: `PowerShell` / `WSL (Ubuntu)` / `CMD`）
  * 新規タブは現在タブの作業フォルダに引きずられず各シェルの既定ホーム（PowerShell / CMD は `%USERPROFILE%`、WSL は `--cd ~`）で起動し、左サイドバー（通常・16 列・12 列・7 列の全 4 スロット）と現在の共有幅・縮小段階を自動で維持
* **常時表示の垂直タブ一覧**
  * 左クリックでタブ切替、アクティブタブの `[x]` クリックでタブを閉じる
  * **マウスドラッグ＆ドロップでタブ順を入れ替え**（ドラッグ中はつかみ元 `↕` と移動先 `▲`/`▼` を表示、非アクティブタブも作業画面を切り替えずに並び替え可能、並び順はホイール切替および `Saved` 状態ファイルへ自動反映）
  * マウスホイールでタブ一覧のスクロール／タブ切替、オーバーフロー時は `^ +N` / `v +N` 表示＆アクティブタブ自動追従
  * マルチバイト文字（日本語）を壊さない安全な幅切り詰め
  * タブ行のダブルクリック（または右クリック）でインラインタブ名リネーム（**日本語 IME 入力対応**、`Enter` 確定 / `Esc` キャンセル）
* **休止タブ復元（メモリ消費ゼロのオンデマンド再開）**
  * 開いていたタブ名・プロファイル・カレントディレクトリ（PowerShell の `cd` 先を含む）・サイドバー幅／折りたたみ状態を `%APPDATA%\Zellij\config\layouts\vertical-tabs-state.kdl` へ自動保存
  * Zellij 再起動後、前回開いていたタブを `─ Saved (N) ─` 配下に休止タブ（`z` マーク表示、移動先フォルダ名付き）として復元（クリックするまでシェルプロセスを起動しないためメモリを消費しません）
  * 休止タブをクリックすると元のディレクトリ・プロファイル・タブ名で再開、`[x]` で休止一覧から削除可能

## ビルドと配置

### 必要環境
* **Rust ツールチェーン（インストール必須）**＋ `wasm32-wasip1` ターゲット
  * ※ 本リポジトリにはビルド済み `.wasm` バイナリを含めていないため、別 PC で導入する場合は **Rust（`rustup`）のインストールが必要** です。
  * 未導入の場合（Windows）：`winget install -e --id Rustlang.Rustup`（または https://rustup.rs/ から導入）→ ターミナル再起動後に `rustup target add wasm32-wasip1`
* Zellij v0.46.1（Windows 11）

### ビルド＆デプロイ
```powershell
cargo build --release --target wasm32-wasip1
powershell -ExecutionPolicy Bypass -File .\deploy.ps1
```
または 1 コマンドでビルド＋配置：
```powershell
powershell -ExecutionPolicy Bypass -File .\deploy.ps1 -Build
```

### 配置先（既定）
* プラグイン：`%APPDATA%\Zellij\data\plugins\vertical-tabs.wasm`
* レイアウト：`%APPDATA%\Zellij\config\layouts\vertical-tabs.kdl`

> **別 PC での動作**：リポジトリ内の `vertical-tabs.kdl` には個人パスを含めず `file:~/AppData/Roaming/...` を記載しており、`deploy.ps1` 実行時にその PC の `%APPDATA%`（または `-ZellijRoot` 指定先）へ自動でスラッシュ統一パス（`file:C:/...`）を展開して配置します。どの PC でも手動のパス書き換えは不要です。

### 起動方法と運用パターン（2 パターンから選択）

単発起動：
```powershell
zellij --layout vertical-tabs
```

普段の運用は次の **2 パターン** から選べます（詳細・別 PC 向け自動セットアップコマンドは **[SETUP_FOR_AI.md](./SETUP_FOR_AI.md)** を参照）。

#### パターン A：作業中プロセス丸ごと維持・即復帰（`-c main` 固定セッション運用）
ウィンドウを `×` で閉じても `agy` などの実行中プロセスを生かしたままにし、開き直すとそのまま即復帰します（OS 再起動／完全終了後のみ `Saved` 休止タブから復帰）。
1. `%APPDATA%\Zellij\config\config.kdl`：
   ```kdl
   default_shell "powershell.exe"
   default_layout "vertical-tabs"
   session_name "main"
   attach_to_session true
   // 推奨: PC 再起動時に Zellij 標準の EXITED 復活が割り込み垂直タブ／Saved 休止タブが崩れるのを防ぐ
   session_serialization false
   // 任意: Ctrl+q 誤爆でのセッション消失を防ぐ場合
   // on_quit "ask_detach"
   ```
2. Windows デスクトップアプリ（`zellij-terminal.exe`）のショートカット設定（重要）：  
   `zellij-terminal.exe` は引数なしで起動すると `config.kdl` の `session_name` / `attach_to_session` を無視して毎回ランダム名の新規セッションを作成します。スタートメニューの `Zellij.lnk` およびタスクバーピン留めショートカットのリンク先末尾に **`-c main`** を付けてください：
   ```text
   C:\Users\<ユーザー名>\AppData\Local\Zellij\zellij-terminal.exe -c main
   ```

#### パターン B：省メモリ・休止タブ（カレントディレクトリのみ）復帰（`-c main` なし）
ウィンドウを閉じたらセッションを生かし続けず、次回起動時は初期 1 タブ＋左サイドバーの `─ Saved (N) ─` からクリックしたタブだけ元の作業フォルダで起動します。
1. `%APPDATA%\Zellij\config\config.kdl`（`session_name` / `attach_to_session` は設定しない）：
   ```kdl
   default_shell "powershell.exe"
   default_layout "vertical-tabs"
   // 推奨: × で閉じた際に裏セッションがゾンビ蓄積してメモリ消費するのを防ぐ
   on_force_close "quit"
   ```
2. ショートカット変更は不要（引数なし `zellij-terminal.exe` のまま）。

#### 設定変更・プラグイン更新後の確認と完全再起動（共通）
* 構文確認：`& "$env:LOCALAPPDATA\Zellij\zellij.exe" setup --check` で `[CONFIG FILE]: Well defined.` を確認
* 完全再起動（デスクトップ版はウィンドウを閉じてもタスクトレイに常駐が残るため、Zellij の外の PowerShell から実行）：
```powershell
& "$env:LOCALAPPDATA\Zellij\zellij.exe" delete-all-sessions --force --yes; Stop-Process -Name zellij -ErrorAction SilentlyContinue
```

詳細は AI 自動導入用の完全手順書 **[SETUP_FOR_AI.md](./SETUP_FOR_AI.md)** を参照してください。

## プロファイル・オプションのカスタマイズ

`vertical-tabs.kdl` 内の `role "main"` プラグイン設定で、プロファイルや動作オプションを編集できます（`"表示名|コマンド"` または `"表示名|コマンド|引数1|引数2"` 形式）。

```kdl
profile_1 "PowerShell|powershell.exe"
profile_2 "WSL (Ubuntu)|wsl.exe"
profile_3 "CMD|cmd.exe"
profile_4 "WSL Debian|wsl.exe|-d|Debian"
profile_5 "PowerShell 7|pwsh.exe|-NoLogo"

// 新規タブの初期作業ディレクトリ（既定: "home" / 現在タブ継承: "inherit" / 任意パス指定可）
// new_tab_cwd "home"
// 休止タブの自動保存・復元を無効にする場合（既定: 有効）
// persist_tabs "false"
// 状態保存用レイアウト名を変更する場合（既定: vertical-tabs-state）
// state_layout "vertical-tabs-state"
```

## テスト

```powershell
cargo test
```
