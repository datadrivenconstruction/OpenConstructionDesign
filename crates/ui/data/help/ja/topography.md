# トポソリッド
@tags 地形, 地形図, サーフェス, 点, 整地, 等高線, トポソリッド, 敷地, terrain, topography, surface, points, pad, contours, toposolid, site
@context site.toposolid site.edit_points
@commands site.toposolid site.toposolid_import site.boundary site.subregion site.pad site.smooth site.flatten site.edit_points site.contours site.properties
@see coordinates views_3d levels

トポソリッドは、標高を持つ点から作成される敷地のサーフェスです。コマンドは「建築」タブの敷地グループにあります。

## steps
1. 点によるトポソリッド:[[cmd:site.toposolid]]:平面で点をクリックします。数値と `Enter` で、続く点の標高を設定し、`Enter` で作成します。
2. 測量ファイルからのトポソリッド:[[cmd:site.toposolid_import]]:CSV、TXT、XYZ、PTS、TSVの点、またはDXFとIFC。
3. トポソリッドの境界:[[cmd:site.boundary]]。独自のマテリアルを持つサブ領域:[[cmd:site.subregion]]。
4. 建物の整地面:[[cmd:site.pad]]:輪郭を描き、数値と `Enter` で標高を設定します。切土と盛土の体積はステータスバーに表示されます。
5. 領域の平滑化または平坦化:[[cmd:site.smooth]]、[[cmd:site.flatten]]。個別の点:[[cmd:site.edit_points]](3Dではグリップを垂直にドラッグします)。
6. 等高線の表示 / 非表示は [[cmd:site.contours]]、敷地のプロパティは [[cmd:site.properties]] です。

## keys
- `Enter` - 輪郭を確定または適用
- `Backspace` - 最後の点を削除
- `Esc` - 終了

## tips
- 地形は、DWGまたはPDFのアンダーレイから準備すると便利です([[topic:import_cad]])。
- 共有座標に対するプロジェクトの位置:[[topic:coordinates]]。
- 広い敷地では、点の間でサーフェスがたるまないように、十分な数の点が必要です。
