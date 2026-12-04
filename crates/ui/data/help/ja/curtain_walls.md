# カーテンウォール
@tags カーテンウォール, マリオン, パネル, ガラス, ファサード, curtain wall, mullion, panel, glazing, facade
@context arch.curtain_wall sel:curtain mod.curtain_edit
@commands arch.curtain_wall mod.curtain_edit mass.curtain_by_face
@see walls doors_windows masses

カーテンウォールは、マリオン(縦・横のプロファイル)とパネル(ガラス、ソリッド、ドア)を持つ、グリッド状の区画で構成されたガラスのファサードです。

## steps
1. `CW`([[cmd:arch.curtain_wall]])と入力し、通常の壁と同様に始点と終点を指定します。
2. ツールは壁ツールと同様に動作します。区画を連続して作成でき、`A` で円弧を切り替えます。グリッド間隔(UとV)は、選択したカーテンウォールのプロパティで設定します。
3. カーテンウォールを選択して [[cmd:mod.curtain_edit]] を開きます。区画ごとのグリッド編集、マリオンの追加と削除ができます。
4. マリオンはピン留めでき、壁を変更しても再計算されません。
5. 選択したセルのパネルタイプ(ガラス、ソリッド、ドア)を変更します。
6. コーナー結合、勾配、曲面のカーテンウォールも編集パネルで扱えます。

## keys
- `CW` - カーテンウォール
- `Tab` - スナップの切り替え、`A` - 円弧 / 直線
- `Enter` - 確定、`Esc` - 終了
- `Ctrl+Z` - 元に戻す

## tips
- マスの面へのカーテンウォール:[[cmd:mass.curtain_by_face]]([[topic:mass_by_face]])。
- ピン留めしたマリオンは、解除するまで動きません。
- カーテンウォールにドアを設けるには、パネルをドアパネルに置き換えます。
