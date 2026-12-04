# 要素の選択
@tags 選択, 窓選択, フィルタ, 拾う, select, selection, box select, filter, pick
@context edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project
@commands edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project mod.select_similar mod.select_filter
@see query_bulk modify visibility

選択はエディタの待機状態です。すべての操作は選択した要素から始まります。選択した要素にはグリップと仮寸法がすぐに表示され、別の編集モードはありません。

## steps
1. 要素をクリックします。空いた場所をクリックすると選択が解除されます。
2. `Ctrl`+クリックで要素を選択に追加し、`Shift`+クリックで選択から除外します。ボックスのドラッグでも選択できます。左から右へ囲むと完全に内側にあるものだけ(窓)、右から左へ囲むと触れているものすべて(交差)が選択されます。
3. カーソル下で `Tab` を押すと、その位置にある候補を順に切り替えます。
4. ビュー内のすべてを選択するには `Ctrl+A`([[cmd:edit.select_all]])を押します。
5. 選択を広げる:[[cmd:mod.select_same_cat]](ビュー内の同じカテゴリ)または [[cmd:mod.select_same_cat_project]](プロジェクト全体)。
6. フィルタで絞り込みます([[cmd:mod.select_filter]]、`SX`)- カテゴリ、ピン留め、リンクで絞り込めます。
7. 選択の内訳はステータスバーに表示されます。

## keys
- `Ctrl` + クリック - 追加
- `Ctrl` + ボックス - 追加、`Shift` + クリック - 除外
- `Tab` - 次の候補
- `Ctrl+A` - ビュー内をすべて選択
- `Ctrl+Shift+A` - 類似を選択
- `Esc` - 選択を解除

## tips
- 選択した要素をドラッグすると、グリップによる移動になります。コピーはコピーコマンドで行います。
- 「幅900を超えるドア」のような条件には、クエリを使います([[topic:query_bulk]])。
