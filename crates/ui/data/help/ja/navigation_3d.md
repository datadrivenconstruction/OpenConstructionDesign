# 3Dの操作
@tags 3D, オービット, カメラ, 回転, パン, ズーム, orbit, camera, rotate, pan, zoom
@commands view.3d view.zoom_fit view.zoom_sel view.section_box view.style
@see views_3d section_box big_files

3Dビューでは、カメラが注目点の周りを周回します。カメラはモデルに影響しません。選択とハイライトは平面と同様に機能します。

## steps
1. 3Dを開きます:`Ctrl+3`([[cmd:view.3d]])。
2. 回転: `Shift` を押しながら中ボタンでドラッグします。左ボタンは選択、選択枠、要素の移動に使います。
3. 画面移動: 中ボタンでドラッグします。中ボタンがない場合は `Space` を押しながらドラッグします (`Space` + `Shift` で回転)。
4. ズーム:ホイール - カーソル下の点に向かってズームします。
5. モデル全体を表示:ビュー上で `F` を押すか、中ボタンをダブルクリックします。[[cmd:view.zoom_fit]] でも可能です。
6. 選択をズーム:[[cmd:view.zoom_sel_3d]]。ホームビュー:[[cmd:view.home_3d]]。透視投影または平行投影:[[cmd:view.projection]]。ウォークとフライ:[[cmd:view.walk]](`WASD`、マウスで視線、`Esc` で終了)。
7. 内部を見るには、[[topic:section_box]] でモデルを絞るか、一部を分離表示します([[topic:visibility]])。

## keys
- 左ボタン - 選択、選択枠、移動
- 中ボタンドラッグ - 画面移動
- `Shift` + 中ボタン、または `Space` + `Shift` + ドラッグ - 回転
- ホイール - カーソル位置へズーム
- `F` - 全体表示
- `Ctrl+3` - 3Dビュー

## tips
- マウス設定にはゲーム方式 (右ボタンで回転、`WASD` で移動) と以前の方式 (左ボタンで回転) もあります。
- 3Dで要素をクリックすると選択されます。グリップ(壁の端部、高さ、レベル)は3D上で直接ドラッグできます。
- 重いモデルについては [[topic:big_files]] を参照してください。
