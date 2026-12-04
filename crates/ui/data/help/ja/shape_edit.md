# 床の輪郭と形状
@tags 輪郭, 勾配, 床の形状, スケッチ, サブエレメント, outline, slope, floor shape, sketch, sub-elements
@context ctx.floor.shape ctx.floor.sketch
@commands ctx.floor.shape ctx.floor.sketch arch.floor
@see floors roofs openings_shafts

床の編集には2種類あります。輪郭(境界スケッチ)と形状(個々の頂点と辺の高さ。勾配や排水の作成に使います)です。

## steps
1. 床を選択します。
2. [[cmd:ctx.floor.sketch]](「境界を編集」)で境界を編集します。頂点、円弧、楕円、スプラインを扱え、穴は内側のループです。
3. [[cmd:ctx.floor.shape]](「サブエレメントを修正」)で、頂点と辺にグリップが表示されます。
4. グリップをドラッグするか、高さを入力します。高さはスラブのレベルから測定されます(`+50`、`-20`)。
5. 平らな勾配をつけるには、片側の2つの頂点を上げます。排水を作るには、内側の頂点を下げます。
6. `Enter` で確定します。`Esc` で現在の編集をキャンセルします。

## keys
- `Enter` - 適用
- `Esc` - 未完了の編集をキャンセル
- `Tab` - 次の頂点または辺
- `Ctrl+Z` - 元に戻す

## tips
- 形状は実際のソリッドで計算されるため、勾配は断面、数量、IFCに反映されます。
- スケッチの辺が閉じていない場合、エディタは赤で強調表示し、理由を説明します。
- スケッチによる開口は [[topic:openings_shafts]] にあります。
