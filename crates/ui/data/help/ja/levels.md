# レベル
@tags レベル, 階, 階高, 高さ, 標高, level, storey, floor level, elevation, height
@context mgr.level arch.level str.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay
@commands mgr.level arch.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay view.plan
@see grids walls navigation_2d

レベルは高さを定義します。壁、床、平面図はレベルに関連付けられます。平面ビューは常に1つのレベルに属し、新しい要素はそのレベル上に作図されます。

## steps
1. プロジェクトブラウザ、または断面 / 立面でレベルを切り替え、その標高を確認します([[topic:sections_elevations]])。
2. [[cmd:mgr.level]](`LV`)を実行します。「新規レベル」ダイアログで名前とメートル単位の標高(例:`3,000`)を入力すると、レベルが作成され、アクティブになります。
3. 平面ビューは常にアクティブなレベルに属します。[[cmd:view.plan]] で平面に戻ります。
4. [[cmd:mgr.level_rename]](`LR`)は現在のレベルの「レベル」ダイアログ(名前と標高)を開きます。[[cmd:mgr.level_delete]](`LX`)は現在のレベルを削除します。
5. `Ctrl+PageUp` / `Ctrl+PageDown` で階を切り替えます。
6. 壁を揃えるには、下のレベルのアンダーレイをオンにします - `UL`([[cmd:view.underlay]])。

## keys
- `LV` - 新規レベル
- `LR` - 名前 / 標高の変更、`LX` - 削除
- `Ctrl+PageUp` / `Ctrl+PageDown` - 上 / 下のレベル
- `UL` - 下のレベルのアンダーレイ

## tips
- レベルに関連付けた壁は、その標高に追従します。壁の上端は上のレベルに関連付けられます([[topic:wall_profile]])。
- レベルの符号と範囲はビューごとに設定され、断面ではグリップでドラッグできます。
