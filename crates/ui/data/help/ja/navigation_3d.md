# 3Dの操作
@tags 3D, オービット, カメラ, 回転, パン, ズーム, orbit, camera, rotate, pan, zoom
@commands view.3d view.zoom_fit view.zoom_sel view.section_box view.style
@see views_3d section_box big_files

3Dビューでは、カメラが注目点の周りを周回します。カメラはモデルに影響しません。選択とハイライトは平面と同様に機能します。

## steps
1. 3Dを開きます:`Ctrl+3`([[cmd:view.3d]])。
2. オービット:マウスの左ボタンでドラッグします。
3. パン:中ボタンでドラッグするか、`Shift` を押しながら左ボタンでドラッグします。
4. ズーム:ホイール - カーソル下の点に向かってズームします。
5. モデル全体を表示:ビュー上で `F` を押すか、中ボタンをダブルクリックします。[[cmd:view.zoom_fit]] でも可能です。
6. 選択をズーム:[[cmd:view.zoom_sel_3d]]。ホームビュー:[[cmd:view.home_3d]]。透視投影または平行投影:[[cmd:view.projection]]。ウォークとフライ:[[cmd:view.walk]](`WASD`、マウスで視線、`Esc` で終了)。
7. 内部を見るには、[[topic:section_box]] でモデルを絞るか、一部を分離表示します([[topic:visibility]])。

## keys
- 左ボタンのドラッグ - オービット
- 中ボタンのドラッグまたは `Shift` + 左ボタン - パン
- ホイール - カーソル位置へズーム
- `F` - 全体表示
- `Ctrl+3` - 3Dビュー

## tips
- 3Dで要素をクリックすると選択されます。グリップ(壁の端部、高さ、レベル)は3D上で直接ドラッグできます。
- 重いモデルについては [[topic:big_files]] を参照してください。
