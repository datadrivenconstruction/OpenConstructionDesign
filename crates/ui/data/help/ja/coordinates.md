# 座標と測地系
@tags 座標, 測地系, 原点, 真北, coordinates, georeference, origin, true north
@context mgr.coords
@commands mgr.coords mgr.project_info
@see linked_models topography units

座標は、プロジェクトを外部の世界(共有原点、北に対する回転、敷地内の位置)に関連付けます。リンクやデータ交換に必要です。

## steps
1. `GC`([[cmd:mgr.coords]])を開きます。
2. プロジェクト原点と、北に対する回転角を設定します。
3. 基準点の座標と標高を入力します(メートルまたはプロジェクト単位)。
4. 確定すると、バックグラウンドモデルとアンダーレイが設定に従って移動します。
5. リンクモデルには同じ原点を使用します:[[topic:linked_models]]。
6. プロジェクト情報(名称、住所)- [[cmd:mgr.project_info]]。

## keys
- `GC` - 座標
- `Esc` - ウィンドウを閉じる
- `Ctrl+Z` - 元に戻す

## tips
- 作業を始める前に測地系を設定します。後からずらすと、すべてのリンクに影響します。
- 単位と精度:[[topic:units]]。
- 座標はIFC出力に反映されます。
