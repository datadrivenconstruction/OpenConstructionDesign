# ドアと窓
@tags ドア, 窓, 開口, 開き勝手, 吊元, door, window, opening, swing, hinge
@context arch.door arch.window sel:opening mod.distribute
@commands arch.door arch.window mod.distribute mod.change_type arch.opening
@see walls openings_shafts families

ドアと窓は壁に挿入します。壁の開口とその層は自動的に作成され、要素を移動すると追従します。

## steps
1. `DO`([[cmd:arch.door]])または `WN`([[cmd:arch.window]])と入力します。
2. オプションバーでタイプ(幅、高さ、腰高)を選ぶか、ライブラリから読み込みます - [[topic:families]]。
3. 壁にカーソルを合わせます。プレビューは壁の軸に沿ってスナップし、要素が収まらない場合(壁の外、壁より上、他の要素との重なり)はエラーが表示されます。
4. `Space` - 向きの反転、`F` - 吊元の反転。
5. クリックして挿入します。または数値を入力して `Enter` を押します。これはカーソルに最も近い壁端から開口の端までの距離です。
6. 同一の窓を等間隔で並べるには [[cmd:mod.distribute]](`DB`)を使います。ドアまたは窓を選び、個数を入力して `Enter` を押します。`Space` で等間隔 / ピッチを切り替えます。

## keys
- `DO` - ドア、`WN` - 窓
- `Space` - 向き、`F` - 吊元
- `DB` - 壁に沿って等間隔配置

## tips
- 選択したもののタイプは `CY`([[cmd:mod.change_type]])で変更します。
- 選択したドアには仮寸法が表示されます。数値をクリックして新しい値を入力します。
