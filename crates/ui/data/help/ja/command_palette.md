# コマンドパレットと検索
@tags パレット, 検索, 探す, コマンド, どこにある, palette, search, find, command, where is
@context app.palette app.where_is app.find
@commands app.palette app.where_is app.find app.repeat
@see shortcuts query_bulk interface

`Ctrl+K` のパレットで、コマンド、ビュー、レベル、要素、パラメータ、クエリなど、あらゆるものを検索できます。各コマンドのリボン上の位置とキーも表示されます。

## steps
1. `Ctrl+K`([[cmd:app.palette]])を押すか、トップバーの検索欄をクリックして名前を入力します。単語の一部だけで十分です。
2. 矢印キーで結果を選び、`Enter` で実行します。コマンドは現在の選択に対して実行されます。
3. `doors width>900` のようなクエリで要素が一覧表示され、`->` で変更できます([[topic:query_bulk]])。
4. `Ctrl+Shift+K`([[cmd:app.where_is]])は「どこにある...」です。他のソフトで慣れた概念を自分の言葉で入力すると、エディタが対応するコマンドを示します。
5. `Ctrl+F`([[cmd:app.find]])で検索欄にフォーカスした検索ウィンドウが開きます。`Ctrl+H`([[cmd:edit.find_replace]])で置換行が追加されます。「一致をすべて選択」で見つかった要素が選択されます。要素、ビュー、パラメータを名前で探すにはこのパレットを使います。
6. 直前のコマンドの繰り返し:[[cmd:app.repeat]]。

## keys
- `Ctrl+K` - パレット
- `Ctrl+Shift+K` - 「どこにある...」
- `Ctrl+F` - テキスト検索
- `Ctrl+H` - テキストの検索と置換
- `Ctrl+P` - ビューへ移動

## tips
- パレットには、要素、ビュー、レベル、保存済みのプロジェクトフィルタも表示されます。
- 最近使ったコマンドが先頭に表示されます。
