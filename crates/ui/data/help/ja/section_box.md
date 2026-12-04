# 断面ボックス
@tags 断面ボックス, クリップ, 切り取り, 内部, section box, clip, cut away, inside
@context view.section_box
@commands view.section_box view.3d mod.isolate
@see views_3d big_files navigation_3d

断面ボックスは、3Dビューを直方体の範囲でクリップし、内側のみを表示します。建物の内部を見たり、重いシーンを軽くしたりするのに最適な方法です。

## steps
1. 3Dを開きます(`Ctrl+3`)。
2. `BX`([[cmd:view.section_box]])を押します。コマンドはトグルで、ボックスは0.3 mの余白を付けてモデルを包みます。
3. ボックスの面(ハンドル)をドラッグして、クリップ面を移動します。
4. カメラをオービットして、必要な側から切断面を確認します。
5. もう一度実行するとボックスがオフになり、モデル全体が戻ります。
6. 1つの階だけを表示するには、上面と下面をそのレベルに移動します。
7. 選択した要素の周りにボックスを作成:[[cmd:view.section_box_fit]]。面の切断塗りつぶし:[[cmd:view.section_caps]]。1つのレベルの3Dビュー:[[cmd:view.level_3d]]。

## keys
- `BX` - 断面ボックスのオン / オフ
- `Ctrl+3` - 3D
- `F` - 全体表示

## tips
- ボックスは表示にのみ影響します。モデルは変更されず、集計表では全体が保持されます。
- 大きなモデルでは、範囲を限定すると描画が大幅に高速化されます([[topic:big_files]])。
- ボックスは分離表示と組み合わせられます([[topic:visibility]])。
