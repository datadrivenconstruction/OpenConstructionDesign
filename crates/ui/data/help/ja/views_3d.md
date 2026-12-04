# 3Dビュー
@tags 3D, 影, 表示スタイル, リアル, シェーディング, shadows, display style, realistic, shaded
@context view.3d view.style view:3d
@commands view.3d view.style view.thin_lines view.section_box
@see navigation_3d section_box big_files

3Dビューは、影とガラスの正しい並べ替えを伴って、モデル全体を一度に表示します。

## steps
1. 3Dを開きます:`Ctrl+3`([[cmd:view.3d]])。
2. カメラはマウスで操作します([[topic:navigation_3d]])。
3. 表示スタイル:`VS`([[cmd:view.style]]):シェーディング、整合性のある色、隠線処理、ワイヤフレーム、透視(X線)。3Dでのカテゴリの表示設定:[[cmd:view.vg_3d]]。ビューは保存できます([[cmd:view.save_3d]])。
4. 内部を見るには、断面ボックスでモデルを絞ります([[topic:section_box]])。
5. 3Dでの選択、グリップ、編集は、平面と同様に機能します。

## keys
- `Ctrl+3` - 3Dビュー
- `F` - 全体表示

## tips
- 重いモデルでは、断面ボックスを使うか、必要な部分を分離表示します([[topic:big_files]])。
