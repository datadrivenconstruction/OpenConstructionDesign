# ファイルとプロジェクト
@tags ファイル, プロジェクト, 新規, 開く, 整理, file, project, new, open, purge
@context file.new file.open file.save file.save_as mgr.project_info mgr.purge
@commands file.new file.open file.save file.save_as mgr.project_info mgr.purge
@see autosave import_ifc export

プロジェクトは1つのデータベースファイルです。ここでは、主なファイル操作とプロジェクト管理のコマンドを説明します。

## steps
1. スタート画面には、「新規モデル」(壁から開始)、「開く...」、「インポート」と、最近使ったファイルの一覧があります。`Ctrl+O`([[cmd:file.open]])とメニュー「ファイル > インポート...」で「インポート」ウィンドウが開きます:`.ifc` / `.ifczip`、`.dxf` / `.dwg`、`.pdf`、`.xlsx`、`.rvt` / `.rfa`。
2. 保存は `Ctrl+S`([[cmd:file.save]])です。`Ctrl+Shift+S`([[cmd:file.save_as]])で別名保存します。保存の合間は、自動保存のスナップショットが作業を守ります:[[topic:autosave]]。
3. プロジェクト情報(名称、住所、発注者、組織、署名、段階)- [[cmd:mgr.project_info]]。
4. 整理:[[cmd:mgr.purge]](`PU`)は未使用のタイプとファミリを削除します。元に戻す操作1回で復元できます。
5. 他のプログラムとのデータ交換 - [[topic:export]]。外部ファイルの取り込み - [[topic:import_ifc]]、[[topic:import_rvt]]。

## keys
- `Ctrl+O` - 開く / インポート
- `Ctrl+Z` - 元に戻す

## tips
- プロジェクトは1つのデータベースファイルです。コピーは別の場所に保管します。
- サンプル住宅:[[cmd:help.sample]]。
