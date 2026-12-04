# 床とスラブ
@tags 床, スラブ, 層, デッキ, floor, slab, layers, deck
@context arch.floor str.slab sel:floor
@commands arch.floor str.slab ctx.floor.shape mass.slab_by_face
@see shape_edit openings_shafts roofs

床は、輪郭、厚さ、タイプを持つ層構成の要素です。建築の床は `FL`、構造スラブは `SB` で作成します。

## steps
1. `FL`([[cmd:arch.floor]])または `SB`([[cmd:str.slab]])と入力します。
2. 閉じた壁のループの内側をクリックすると、輪郭が自動的に拾われます。`Space` で、軸基準 / 内側の面基準を切り替えます(プレビューに面積が表示されます)。
3. または、長さを入力しながら点で輪郭を描きます。
4. オプションパネルでタイプとレベルを選択します。高さオフセットはプロパティで設定します。
5. `Enter` で確定します。床はすべてのビューと数量に反映されます。
6. 既存の床(サンプル、IFC、フォームからのもの)は [[topic:shape_edit]] で編集します。

## keys
- `FL` - 床、`SB` - 構造スラブ
- `Space` - 軸基準 / 面基準
- `Enter` - 確定、`Esc` - 終了
- `Backspace` - 最後の点を削除

## tips
- 床の開口は [[topic:openings_shafts]] にあります。シャフトは通過するすべての床を切り欠きます。
- マスの面への床:[[cmd:mass.slab_by_face]]([[topic:mass_by_face]])。
