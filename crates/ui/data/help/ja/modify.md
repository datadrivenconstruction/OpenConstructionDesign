# 修正:移動、コピー、回転など
@tags 修正, 移動, コピー, 回転, 鏡像, 配列, 位置合わせ, オフセット, トリム, modify, move, copy, rotate, mirror, array, align, offset, trim
@context mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete mod.cut_geom
@commands mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete
@see selection snaps undo_history clipboard

修正コマンドは現在の選択に対して動作します。先に要素を選択してからコマンドを実行します。結合、開口、寸法は自動的に再計算され、結果は履歴の1件になります。

## steps
1. コマンドを実行します。コマンド自体が選択を求めるか(「要素を選択、`Enter` で完了」)、事前に選択した要素が使用されます([[topic:selection]])。
2. コマンド:[[cmd:mod.move]](`MV`)、[[cmd:mod.copy]](`CO`)、[[cmd:mod.rotate]](`RO`)、[[cmd:mod.mirror]](`MM`)、[[cmd:mod.array]](`AR`)。
3. 基点と2点目を指定するか、数値を入力します。距離(移動)、角度(回転)、個数(配列)です。オプションバーには「コピー」、「拘束」、「複数」、「個数」、「最後まで」、「放射状」があります。
4. 壁:[[cmd:mod.align]](`AL`、基準線を指定してから壁を指定)、[[cmd:mod.offset]](`OF`、側をクリックして距離を入力)、[[cmd:mod.trim]](`TR`、コーナーにトリム)、[[cmd:mod.extend]](`EX`、境界を指定してから壁を指定)、[[cmd:mod.split]](`SL`、点をクリックするか端からの距離を入力)。
5. `Enter` またはクリックで確定します。描いた軸による鏡像 - [[cmd:mod.mirror_draw]](`DM`)。「コピー」オプションを使うと元の要素が残ります。
6. 選択を削除します - [[cmd:mod.delete]](`DE`、`Del`)。

## keys
- `MV` `CO` `RO` `MM` `DM` - 移動、コピー、回転、鏡像(軸を選択 / 軸を描く)
- `AR` - 配列、`OF` - オフセット、`AL` - 位置合わせ
- `TR` / `EX` / `SL` - トリム、延長、分割
- `Space` - 回転中:新しい中心を指定
- `Del` - 削除

## tips
- 選択した要素は、コマンドなしでグリップによる移動もできます。
- スナップ(`Tab`)はすべての修正コマンドで機能します:[[topic:snaps]]。
