# 柱と梁
@tags 柱, 梁, 構造, 部材, column, beam, structural, member
@context arch.column str.column str.beam struct.beam_pick str.at_grids
@commands arch.column str.column str.beam str.at_grids str.beam_system
@see grids structure

柱と梁は、建築(`CL`)または構造(`SC`、`BM`)として作成します。プロファイルは、ライブラリの標準断面またはカスタム断面です。

## steps
1. 柱:`SC`([[cmd:str.column]])または `CL`([[cmd:arch.column]])と入力し、タイプを選んで点をクリックします。通り芯の交点への柱配置:[[cmd:str.at_grids]]。
2. 配置前に `Space` で柱を90度回転します。隣接する通り芯や壁までの仮寸法は、長さを入力して編集できます。
3. 梁:`BM`([[cmd:str.beam]])- 始点と終点を指定します。断面タイプと高さはオプションバーにあります。ツールは梁を連続して作成します(1本の終点が次の始点になります)。`Space` で始点と終点を入れ替えます。
4. 梁の端部と高さはグリップのドラッグで変更します。プロファイルの回転と高さはプロパティで編集します。
5. 通り芯へのスナップ:`Tab` でスナップを切り替えると、柱が通り芯の交点にぴったり配置されます。
6. 等間隔の梁の列は [[cmd:str.beam_system]] で作成します([[topic:structure]])。

## keys
- `CL` / `SC` - 柱、`BM` - 梁
- `Space` - 90度回転(柱)、始点と終点の入れ替え(梁)
- `Tab` - スナップ
- `Enter` / `Esc` - 確定 / 終了

## tips
- オプションバーで、柱のベースオフセットと上端(上のレベルまたは高さ)を指定できます。
- プロファイルはライブラリから読み込めます:[[topic:families]]。
- 梁と柱は断面情報とともにIFCに出力されます。
