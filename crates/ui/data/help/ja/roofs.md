# 屋根
@tags 屋根, 勾配, 切妻, ドーマー, 押し出し, roof, pitch, gable, dormer, extrusion
@context arch.roof arch.roof_extrusion arch.dormer arch.roof_opening
@commands arch.roof arch.roof_extrusion arch.dormer arch.roof_opening mass.roof_by_face
@see wall_profile openings_shafts ceilings

屋根は、外形(指定した勾配の屋根面と妻面)から作成するか、プロファイルを軸に沿って押し出して作成します。ドーマーと屋根の開口は、スケッチで屋根を切り欠きます。

## steps
1. 外形による屋根:`RF`([[cmd:arch.roof]])- 平面で輪郭の点をクリックします。`Enter` または最初の点のクリックで確定します。
2. 各辺には「勾配を定義」フラグがあります。`Space` で最後の辺に対して切り替えます(妻側の辺には勾配がありません)。勾配角はオプションバーにあります。
3. 押し出しによる屋根:直線の壁を1枚選択して `RX`([[cmd:arch.roof_extrusion]])を実行すると、壁の上に勾配30度の切妻プロファイルが作成され、奥行きは最も離れた平行な壁までになります。
4. ドーマー:[[cmd:arch.dormer]] - 屋根面上の開口の輪郭を描きます。
5. 屋根の開口:[[cmd:arch.roof_opening]] - 点で輪郭を描きます。
6. 「上端を接続」で壁の上端を屋根に接続します([[topic:wall_profile]])。
7. 選択した屋根の形状:[[cmd:arch.roof_gable]]、[[cmd:arch.roof_hip]]、[[cmd:arch.roof_mansard]]。結合:[[cmd:arch.roof_join]]。端部:鼻隠し [[cmd:arch.fascia]]、雨樋 [[cmd:arch.gutter]]、天窓 [[cmd:arch.skylight]]。

## keys
- `RF` - 外形による屋根、`RX` - 押し出しによる屋根
- `Enter` - 輪郭を確定
- `Space` - 最後の辺の「勾配を定義」を切り替え
- `Esc` - 終了

## tips
- マスの面への屋根:[[cmd:mass.roof_by_face]]([[topic:mass_by_face]])。
- 勾配角は、屋根を確定する前にオプションバーで設定します。
