# 通り芯と参照面
@tags 通り芯, グリッド, 軸, 参照面, 基準, grid, axes, reference plane, datum
@context arch.grid arch.grid_pick str.grid mgr.grid arch.refplane str.refplane
@commands arch.grid str.grid mgr.grid arch.refplane str.refplane str.at_grids
@see columns_beams levels snaps

通り芯は調整の基準です。柱と梁は交点に配置され、寸法は通り芯から取られます。参照面は、作図時にスナップできる補助線です。

## steps
1. [[cmd:arch.grid]](`GR`)または [[cmd:mgr.grid]](`GD`)を実行し、通り芯の始点と終点を指定します。
2. 通り芯は2点ツールです。終点の後に次の線が再び始まります(オプションバーで「連続」がオンの場合を除く)。長さを入力して終点を指定できます。
3. 通り芯の符号は自動的に付けられます。横線には文字、縦線には数字が付き、符号はプロパティで変更できます。
4. 補助線 - [[cmd:arch.refplane]](`RP`):壁やコンポーネントをスナップできます。
5. すべての交点に柱を配置 - [[cmd:str.at_grids]]([[topic:columns_beams]])。
6. 整列とロックの拘束は、選択した通り芯の拘束パネルで設定します。

## keys
- `GR` / `GD` - 通り芯、`RP` - 参照面
- `Esc` - 入力した点を消去、もう一度 `Esc` で終了

## tips
- 通り芯の範囲と符号はビューごとに独立しています。必要な平面で端部のグリップをドラッグします。
- 通り芯は、その高さを切る、すべての平面と断面に表示されます。
- 通り芯からの角度寸法と半径寸法は [[topic:dimensions]] にあります。
