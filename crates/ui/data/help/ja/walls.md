# 壁
@tags 壁, 壁タイプ, 厚さ, wall, walls, thickness, wall type
@context arch.wall str.wall sel:wall
@commands arch.wall str.wall arch.wall_room arch.wall_pick mod.wall_edit ctx.wall.profile
@see wall_layers wall_joins wall_profile doors_windows

壁は、軸、高さ、タイプを持つ層構成の要素です。線分(直線と円弧)の連なりとして描き、コーナーの結合、交差、開口は自動的に作成されます。

## steps
1. `WA`([[cmd:arch.wall]])と入力します。耐力壁には `SW`([[cmd:str.wall]])を使います。
2. オプションパネルで、タイプ、レベル、高さを選択します。
3. 点をクリックするか、長さを入力します:`3500`、`3.5m`、`12'6"`。最後の点からの相対オフセットは `@dx;dy` です。角度は入力しません。ポインタは45度の倍数にスナップします。
4. `A` で直線と円弧を切り替えます。`Tab` でカーソル下のスナップを切り替えます。
5. `C` で輪郭を閉じ、`Enter` でチェーンを終了し、`Esc` でコマンドを終了します。
6. 壁を選択すると、端部と円弧のグリップ、仮寸法がすぐに表示されます。層と結合は [[topic:wall_layers]] と [[topic:wall_joins]] で編集します。

## keys
- `WA` - 壁、`SW` - 耐力壁、`WR` - 部屋の輪郭による壁
- `A` - 円弧 / 直線、`Tab` - 次のスナップ
- `C` - 閉じる、`Enter` - 確定、`Esc` - 終了
- `WL` - 線による壁([[cmd:arch.wall_pick]]):図面の線をクリックします。`F` で線上の軸 / 面、`Tab` でつながったチェーン
- `Backspace` - 入力した数字を消去

## tips
- 壁のタイプ、レベル、高さはオプションバーで設定します(`H` は新しい壁の高さです)。
- 上端と下端をレベル、屋根、スラブに接続します:[[cmd:e3d.attach_top]]、[[cmd:e3d.attach_base]]([[topic:wall_profile]])。
- ドアと窓は壁の後に配置します。開口は自動的に切り欠かれます([[topic:doors_windows]])。
