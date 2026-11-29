# zellij-vertical-tabs

Windows 11 上の **Zellij v0.46.1** 向けに作成した、Rust（`zellij-tile = "0.46.1"` / `ZellijSharedPlugin`）製の軽量「常時表示・垂直タブ＋プロファイル選択プルダウン」プラグインです。

## 主な機能

* **最上段コントロールバー（サイズ調整・折りたたみ）**
  * `[|<]`：7 列のスリムバーへ折りたたみ（展開時は `[>|]` で元の幅へ復帰）
  * `[-]` / `[+]`：サイドバー幅を段階的に縮小・拡大（標準幅からさらに `[-]` を押すと 7 列スリムバーへ折りたたみ）
* **アクションバー（Windows Terminal 風 `[ + New ]` / `[ v ]`）**
  * `[ + New ]`：デフォルトプロファイル（既定: PowerShell）で新規タブを作成
  * `[ v ]`：プロファイル選択メニューを展開（既定: `PowerShell` / `WSL (Ubuntu)` / `CMD`）
  * 新規タブ作成時も左サイドバー（通常＋スリムスロット）と現在幅を自動で維持
* **常時表示の垂直タブ一覧**
  * 左クリックでタブ切替、アクティブタブの `[x]` クリックでタブを閉じる
  * マウスホイールでタブ一覧のスクロール／タブ切替、オーバーフロー時は `^ +N` / `v +N` 表示＆アクティブタブ自動追従
  * マルチバイト文字（日本語）を壊さない安全な幅切り詰め
  * タブ行のダブルクリック（または右クリック）でインラインタブ名リネーム（`Enter` 確定 / `Esc` キャンセル）

## ビルドと配置

### 必要環境
* Rust ツールチェーン + `wasm32-wasip1` ターゲット（`rustup target add wasm32-wasip1`）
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

### 起動方法
```powershell
zellij --layout vertical-tabs
```
常時デフォルトで有効にする場合は、`%APPDATA%\Zellij\config\config.kdl` に次を追記します：
```kdl
default_layout "vertical-tabs"
```

## プロファイルのカスタマイズ

`vertical-tabs.kdl` 内の `role "main"` プラグイン設定に `profile_N` を追加・編集できます（`"表示名|コマンド"` または `"表示名|コマンド|引数1|引数2"` 形式）。

```kdl
profile_1 "PowerShell|powershell.exe"
profile_2 "WSL (Ubuntu)|wsl.exe"
profile_3 "CMD|cmd.exe"
profile_4 "WSL Debian|wsl.exe|-d|Debian"
profile_5 "PowerShell 7|pwsh.exe|-NoLogo"
```

## テスト

```powershell
cargo test
```
