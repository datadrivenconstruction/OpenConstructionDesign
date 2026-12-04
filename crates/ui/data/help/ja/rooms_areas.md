# 部屋、区切り、ゾーン
@tags 部屋, 面積, ゾーン, 区切り, 床面積, room, area, zone, separator, floor area
@context arch.room arch.wall_room arch.room_sep arch.zone sel:room
@commands arch.room arch.wall_room arch.room_sep arch.zone ann.tag_all
@see tags_text schedules ceilings

部屋は、壁と区切りの閉じたループで定義され、面積、周長、体積、名前を保持します。面積は壁を変更するたびに再計算されます。

## steps
1. `RM`([[cmd:arch.room]])または `WR`([[cmd:arch.wall_room]])と入力します。どちらも4枚の壁による矩形の部屋を作成します。対角の2点をクリックするか、寸法を入力します。
2. オープンプランの区切り:`RS`([[cmd:arch.room_sep]])。
3. 閉じた壁のループは、壁ツールでも描けます。`WA` で、`C` で輪郭を閉じます([[topic:walls]])。
4. 計算のために部屋をまとめるゾーン:`ZN`([[cmd:arch.zone]])。
5. `TA`([[cmd:ann.tag_all]])ですべての部屋にタグを付けます。名前と番号はプロパティで設定します。
6. 面積は集計表に一覧表示されます([[topic:schedules]])。

## keys
- `RM` / `WR` - 壁による矩形の部屋
- `TA` - すべてにタグ付け

## tips
- 部屋は壁に追従します。壁を移動すると面積が更新されます。
- IFCを読み込むと、部屋はスペースから作成されます。閉じていないものには区切りが追加されます。
