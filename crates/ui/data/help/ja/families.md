# ファミリ、タイプ、ライブラリ
@tags ファミリ, タイプ, ライブラリ, .rfa, タイプ管理, family, type, library, type manager
@context mgr.library mgr.load mgr.types mod.change_type
@commands mgr.library mgr.load mgr.types mgr.params mod.change_type
@see components parameters wall_layers

ファミリは要素のテンプレートで、タイプは寸法とパラメータのセットです。ライブラリにはファミリが保存され、プロジェクトには必要なものだけが読み込まれます。

## steps
1. [[cmd:mgr.library]] を開きます。「コンポーネントライブラリ」には、検索欄とカテゴリ別のファミリ(家具、ドア、窓、衛生、照明、設備機器...)があります。
2. そこでファミリを選択します。ファイルからの `.rfa` ファミリは、インストール済みの `.rvt` / `.rfa` モジュールで読み込まれます([[topic:import_rvt]])。
3. タイプは [[cmd:mgr.types]](`TY`)で管理します。作成、複製、名前変更、パラメータ編集ができます。
4. タイプパラメータはパラメータウィンドウ([[cmd:mgr.params]]、`PA`)で編集します。そのタイプのすべてのインスタンスが一括で更新されます。
5. 選択のタイプを変更するには `CY`([[cmd:mod.change_type]])を押します。操作は1回で、`Ctrl+Z` も1回で戻ります。
6. 未使用のタイプは [[cmd:mgr.purge]](`PU`)で削除します:[[topic:files_projects]]。

## keys
- `TY` - タイプ管理
- `PA` - ファミリパラメータ
- `CY` - タイプ変更
- `Ctrl+Z` - 元に戻す

## tips
- パラメータエディタが書き込むのはタイプの値のみです。ファミリ内部の計算式と既定値はここでは変更されません。
- 壁と床の層や鉄筋の断面もタイプです:[[topic:wall_layers]]。
- プロジェクト全体で共有するパラメータ:[[topic:parameters]]。
