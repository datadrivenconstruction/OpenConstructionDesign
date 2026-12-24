# 面への断面と回転したボックス
@tags 断面, 切断面, 面, 断面ボックス, 回転, 反転
@context view.section_face view.section_flip
@commands view.section_face view.section_flip view.section_box
@see section_box sections_elevations measuring_3d

断面はモデルのどの面にも置くことができ、断面ボックスは鉛直軸まわりに回転できます。

## steps
1. 3D ビューを開いて [[cmd:view.section_face]] を実行し、面をクリックします。その面に切断面が置かれます。
2. 矢印を引くか、プロジェクトの単位でオフセットを入力して切断面を動かします。
3. 丸いハンドルで回すか、角度を入力します。
4. [[cmd:view.section_flip]] で反対側を切り取ります。
5. ボックスを使うときは [[cmd:view.section_box]] でオンにし、ボックスの回転を入力します。

## keys
- `Esc` - 面の選択をやめる
- `Ctrl+Z` - 断面の直前の変更を元に戻す

## tips
- 切断面は材料ごとに塗りつぶしとハッチングで表示されます。塗れない要素は数が表示され、選択できます。
- 保存ビューは切断面と回転を保持します。2.1.1 より前の版ではボックスだけが表示されます。
