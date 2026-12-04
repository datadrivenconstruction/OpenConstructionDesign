# 壁の層と壁の編集
@tags 層, 壁の構成, 厚さ, マテリアル, 複合壁, 壁の編集, layers, wall construction, thickness, material, compound wall, wall edit
@context mod.wall_edit
@commands mod.wall_edit mgr.types mgr.materials mod.change_type
@see walls wall_joins wall_profile families

壁タイプは層(組積、断熱、仕上げなど)で構成され、各層に固有の厚さとマテリアルがあります。[[cmd:mod.wall_edit]] は、選択した壁の編集パネルを開きます。層、結合、垂直構成、開口を扱えます。

## steps
1. 壁を選択して [[cmd:mod.wall_edit]] を実行します。
2. 層タブで、層の追加、削除、並べ替えを行い、厚さとマテリアルを設定します。
3. 層の優先順位が、結合部の整理方法を決めます。優先順位の高い層が、他の層を「貫通」します。
4. 複合壁では、壁を高さ方向に構成の異なる部分に分割します(垂直構成)。層は端部や開口部で回り込ませることができます。
5. 変更をタイプに適用すると([[cmd:mgr.types]]、`TY`)、そのタイプのすべての壁が変わります。選択のタイプ変更は [[cmd:mod.change_type]](`CY`)です。
6. 断面または3Dで結果を確認します。結合部と開口は自動的に再計算されます。

## keys
- `TY` - タイプ管理
- `CY` - 選択のタイプを変更
- `Esc` - 未完了のステップを適用せずにパネルを閉じる
- `Ctrl+Z` - 編集を元に戻す

## tips
- タイプの編集は1回の操作です。`Ctrl+Z` 1回ですべて元に戻ります。
- 結合部で層が「消える」場合は、層の優先順位を確認します。
