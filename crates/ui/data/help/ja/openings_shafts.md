# 開口とシャフト
@tags 開口, シャフト, 穴, 切り取り, ボイド, opening, shaft, hole, cut, void
@context arch.shaft arch.opening str.slab_opening
@commands arch.shaft arch.opening str.slab_opening arch.roof_opening arch.ceiling_opening arch.dormer
@see floors roofs ceilings doors_windows

開口は1つのホスト要素に穴を開けます。シャフトは垂直方向の開口で、通過するすべての床、屋根、天井を切り欠きます。

## steps
1. 壁の開口:`OP`([[cmd:arch.opening]])。ドアや窓は、それ自体の開口を切り欠きます([[topic:doors_windows]])。
2. 床の開口:`SO`([[cmd:str.slab_opening]])- 平面で輪郭を描きます。
3. シャフト:`SH`([[cmd:arch.shaft]])- 輪郭の点をクリックし、`Enter` で確定します。
4. 屋根と天井の開口:[[cmd:arch.roof_opening]] と [[cmd:arch.ceiling_opening]]。ドーマー - [[cmd:arch.dormer]]。
5. 開口の輪郭はグリップで編集します。
6. 結果は平面、断面、3Dに表示されます。

## keys
- `SO` - スラブ開口
- `SH` - シャフト
- `Enter` - 輪郭を確定、`Esc` - 終了

## tips
- シャフトは交差するすべての床、屋根、天井を切り欠くため、個別に編集する必要はありません。
- 開口を削除するには、その要素を削除します。ホストは元の完全な状態に戻ります。
