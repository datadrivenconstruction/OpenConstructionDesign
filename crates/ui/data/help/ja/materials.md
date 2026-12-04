# マテリアルとオブジェクトスタイル
@tags マテリアル, オブジェクトスタイル, 色, ハッチング, material, object styles, color, hatch
@context mgr.materials mgr.object_styles
@commands mgr.materials mgr.object_styles view.filters
@see wall_layers visibility

マテリアルは層の色とパターンを定義し、オブジェクトスタイルはビューにおけるカテゴリの線と塗りつぶしを定義します。

## steps
1. プロジェクトのマテリアル一覧:[[cmd:mgr.materials]]。マテリアルはタイプの層を通じて割り当てます([[topic:wall_layers]])。
2. タイプ内の層にマテリアルを割り当てます([[topic:wall_layers]])。
3. カテゴリごとの線の太さと色:[[cmd:mgr.object_styles]]。
4. 表示フィルタ:[[cmd:view.filters]]。
5. フォームの面には「塗り」でマテリアルを割り当てます([[cmd:mass.paint]])。
6. 平面、断面、3Dで結果を確認します。ハッチングは縮尺によって変わります。

## keys
- `Ctrl+Z` - 元に戻す

## tips
- 1つのマテリアルを多数の層で使えば、1か所の変更で全体に反映されます。
