# 寸法
@tags 寸法, spot elevation, 仮寸法, 計測, 高さ寸法, dimension, temporary dimension, measure
@context ann.dim ann.dim_angular ann.dim_radial ann.spot_elev ann.dim_auto mod.measure
@commands ann.dim ann.dim_angular ann.dim_radial ann.spot_elev ann.dim_auto mod.measure
@see tags_text units snaps

寸法には、恒久的なもの(ビューの注釈)と、要素の配置中や選択中に表示される仮寸法があります。仮寸法の数値は編集できます。

## steps
1. 長さ寸法:`DI`([[cmd:ann.dim]])- 参照を順にクリックし(`Tab` で軸 / 面を切り替え)、空いた場所をクリックして寸法線を配置します。
2. 壁に沿った自動寸法チェーン:`AD`([[cmd:ann.dim_auto]])- 壁を選択すると開口部と壁芯間の寸法が作成されます。壁1枚の場合は、接する同一直線上の壁まで延長されます。複数の壁を選択した場合は、接する同一直線上の区間ごとに1つのチェーンが作成されます。円弧壁はスキップされ、その数がステータスバーに表示されます。
3. 2枚の壁の間の角度は `DA`([[cmd:ann.dim_angular]])、円弧壁の半径は `DR`([[cmd:ann.dim_radial]])です。
4. 高さ寸法(スポット高さ)- `SE`([[cmd:ann.spot_elev]])。
5. 何も作成せずに距離を測る - `MS`([[cmd:mod.measure]])。
6. 仮寸法の値を変更するには、数値をクリックして新しい値を入力します。

## keys
- `DI` `DA` `DR` - 長さ寸法、角度寸法、半径寸法
- `AD` - 壁の寸法チェーン、`SE` - 高さ寸法
- `MS` - 計測
- `Tab` - 参照の選択中に軸 / 面を切り替え

## tips
- 単位と精度:[[topic:units]]。`3500`、`3.5m`、`12'6"` のように入力できます。
- 寸法は通り芯と壁面を拾います。`Tab` で切り替えます。
- 仮寸法には、要素の配置中に隣接する壁や通り芯までの距離が表示されます。
