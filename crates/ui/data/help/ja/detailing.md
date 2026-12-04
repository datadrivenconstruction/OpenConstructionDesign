# 2Dディテール
@tags ディテール, ハッチング, 塗りつぶし領域, 雲マーク, 凡例, 詳細線分, detail, hatch, filled region, revision cloud, legend, detail line
@context ann.detail ann.region ann.detail_line ann.cloud ann.legend
@commands ann.detail ann.region ann.detail_line ann.cloud ann.legend
@see tags_text dimensions sheets

2D要素は1つのビューにのみ存在し、モデルには含まれません。ディテール、線、塗りつぶし領域、リビジョン雲、凡例があります。

## steps
1. 詳細線分:`DL`([[cmd:ann.detail_line]])- ビュー上に線分を引きます。
2. ハッチングと塗りつぶし:`FG`([[cmd:ann.region]])- 閉じた輪郭を描き、パターンを選択します。
3. ライブラリのディテール:`DC`([[cmd:ann.detail]])- 既成のディテールを挿入します。
4. リビジョン雲:`RC`([[cmd:ann.cloud]])- 変更した範囲を囲みます。
5. 凡例:`LG`([[cmd:ann.legend]])- シート用の記号一覧です。
6. ビューをシートに配置します([[topic:sheets]])。2D要素は印刷に反映されます。

## keys
- `DL` `FG` `DC` `RC` `LG`
- `Enter` - 輪郭を確定
- `C` - 線を閉じる
- `Backspace` - 最後の点を削除
- `Esc` - 終了

## tips
- 2D要素はモデルではなくビューに属するため、他の平面には表示されません。
- 雲マークは、変更を含むシートの発行直前に配置します。
- 線と領域は、通常の選択と `Del` で削除します。
