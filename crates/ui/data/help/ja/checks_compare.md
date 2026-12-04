# チェック、分類、比較
@tags チェック, IDS, ルール, 分類, 比較, 差分, check, classification, compare, diff
@context data.check data.classify data.compare view.diff
@commands data.check data.classify data.compare view.diff mod.explain
@see warnings clash linked_models

チェックはルール(IDSを含む)をモデルに適用します。分類は要素にコードを割り当てます。比較はバージョン間の差異を表示します。

## steps
1. `CK`([[cmd:data.check]])でルールセットを選択して実行します。違反が一覧表示され、クリックすると該当要素が選択されます。
2. 修正して再実行します。ステータスバーの緑のマークが結果を示します。
3. 分類:`CF`([[cmd:data.classify]])で体系とコードを入力し、選択した要素、またはそのカテゴリのすべての要素に割り当てます。ウィンドウには既存のコードが一覧表示されます。体系はテキストパラメータ `Classification.<system>` なので、コードはプロパティと集計表に表示されます。
4. バージョン比較:`DF`([[cmd:data.compare]])で差異の一覧が表示されます。[[cmd:view.diff]] で3D上に表示します。
5. 「なぜそうなっているのか」を調べるには `WY`([[cmd:mod.explain]])を使います。選択要素を拘束している内容(レベル、上端と下端の拘束先、結合、ルール、開口、ピン、グループ、フェーズ、警告)を平易な文で一覧表示します。
6. 結果は発行時に役立ちます:[[topic:export]]。

## keys
- `CK` チェック、`CF` 分類、`DF` 比較、`WY` 説明
- `Ctrl+Alt+I` - チェックパネル

## tips
- ルールセットはファイルに保存され、別のプロジェクトにも適用できます。
- 指摘事項の一括修正には [[topic:query_bulk]] を使います。
- モデルの警告は別パネルです:[[topic:warnings]]。
