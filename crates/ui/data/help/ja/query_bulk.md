# クエリと一括編集
@tags クエリ, 検索, フィルタ, 一括編集, query, search, filter, bulk edit
@context data.query mod.select_filter mod.select_similar
@commands data.query mod.select_filter mod.select_similar mod.select_same_cat_project
@see selection parameters xlsx_sync

クエリは、カテゴリと条件で要素を検索し、結果を1回の操作で変更できます。クエリ欄は `Ctrl+K` のパレットにあります。同じエンジンを [[cmd:data.query]](`QY`)としても利用できます。

[[cmd:data.query]] ウィンドウ(`QY`)は、入力中にクエリを解釈します。件数とカテゴリ別のサマリー、またはエラーが平易な言葉で表示されます。メインボタンで結果を選択するか、`->` を使って1回の操作で変更します。有効なクエリはプロジェクトフィルタとして保存でき、保存したフィルタをクリックすると検索結果が選択されます。

## steps
1. `Ctrl+K` を押してクエリを入力します:`doors width>900` または `walls type=Masonry 200 level=2`。
2. 条件は `and`、`or`、`not` と括弧で組み合わせます:`windows or doors`。
3. 結果に一致件数が表示されます。行を選択すると、ビュー内で選択されます。
4. 一括編集には `->` を追加します:`doors width>900 -> width=width+100`。
5. 適用した編集は1つの操作です。`Ctrl+Z` で全体が元に戻ります。
6. よく使うクエリはプロジェクトフィルタとして保存します。「類似を選択」は `Ctrl+Shift+A`([[cmd:mod.select_similar]])です。

## keys
- `Ctrl+K` - クエリ付きパレット
- `Enter` - 実行、`Esc` - 閉じる

## tips
- 演算子:`=`、`<>`、`<`、`>`、`<=`、`>=`、`~`(含む)。単語だけを入力すると、タイプ、名前、タグに一致します。
- キーワードは、対応するすべてのUI言語でも使用できます。
- 単位のない長さはプロジェクト単位として扱われます。`1.2m` と書くこともできます。
