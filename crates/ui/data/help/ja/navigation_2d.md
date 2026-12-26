# 平面の操作
@tags 平面, パン, ズーム, 操作, 全体表示, plan, pan, zoom, navigation, fit
@context view.plan view.zoom_fit view.zoom_sel view.plan_here view:plan
@commands view.plan view.zoom_in view.zoom_out view.zoom_fit view.zoom_sel view.plan_here view.level_up view.level_down
@see navigation_3d levels snaps

平面は主要な作図ビューです。アクティブなレベルが表示されます。パンとズームはモデルを変更せず、履歴にも記録されません。

## steps
1. ズーム:ホイールを回します。ビューは中心ではなくカーソルを基準に拡大縮小されます。`Ctrl` を押しながら中ボタンでドラッグすると滑らかにズームし、中ボタンのダブルクリックで全体を表示します。キーは `+` と `-` です (押し続けると連続してズーム)。作図中に数値を入力するときは `Alt` + `+` と `Alt` + `-` を使います。
2. パン:マウスの中ボタンを押したままドラッグします。
3. モデル全体を表示するには [[cmd:view.zoom_fit]](`Ctrl+0` または `ZF`)を使います。
4. レベルの新しい平面:[[cmd:view.plan]](`PL`)。3Dまたは断面から平面に戻るには `Ctrl+1`([[cmd:view.plan_here]])を押します。
5. レベルの変更は `Ctrl+PageUp` / `Ctrl+PageDown` です([[topic:levels]])。

## keys
- ホイール - カーソル位置へズーム、中ボタン - パン
- `+` / `-` - 拡大 / 縮小
- `Ctrl` + 中ボタン - ズーム
- `Ctrl+0` - 全体表示
- `Ctrl+1` - ここから平面
- `Ctrl+PageUp` / `Ctrl+PageDown` - 上 / 下のレベル

## tips
- ノートパソコンのタッチパッド: 設定のマウス操作の隣にあるタッチパッドをオンにします。2 本指で移動、ピンチまたは `Ctrl` + 2 本指でズーム、`Alt` + 2 本指で 3D ビューを回転します。
- スナップグリッドの間隔はズームに応じて変わります。拡大すると、より正確に作図できます。
- コマンドの実行中でもズームとパンができ、コマンドは中断されません。
- 壁を揃えるには、下のレベルをアンダーレイとして表示します([[cmd:view.underlay]]、`UL`)。
