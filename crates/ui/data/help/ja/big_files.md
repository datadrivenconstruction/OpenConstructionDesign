# 重いモデル
@tags 大容量ファイル, パフォーマンス, 動作が遅い, LOD, 詳細レベル, large files
@commands view.section_box mod.isolate view.hide_cat view.detail_level mgr.purge
@see section_box visibility views_3d import_rvt

大きなモデルはバックグラウンドで読み込まれ、描画対象を絞れば操作性を保てます。主な手段は、分離表示、断面ボックス、カテゴリの非表示、詳細レベルです。

## steps
1. `.rvt` または `.ifc` ファイルは「インポート」ウィンドウから読み込みます([[topic:import_rvt]]、[[topic:import_ifc]])。`.rvt` の読み込みはバックグラウンドで実行され、同ウィンドウに進行状況バーとキャンセルボタンが表示されます。
2. 3Dでは、階またはゾーンの周囲に断面ボックスを設定してシーンを絞ります。`BX`([[cmd:view.section_box]])。
3. 必要な要素を分離表示します - `HI`([[cmd:mod.isolate]])。カテゴリ全体の非表示は [[cmd:view.hide_cat]] です。
4. ビューの詳細レベルを下げます:[[cmd:view.detail_level]]。
5. 未使用のタイプとファミリの削除:[[cmd:mgr.purge]]。

6. 大きなモデルファイルはバックグラウンドで開けます:[[cmd:mgr.open_big]]。メッシュキャッシュ([[cmd:mgr.mesh_cache]])により、インポートしたメッシュの3D表示が高速化されます。3Dではカテゴリを一時的に非表示にできます:[[cmd:view.hide_cat_3d]]。

## keys
- `BX` - 断面ボックス、`HI` - 分離表示、`HC` - カテゴリを非表示
- `HR` - すべて表示

## tips
- 必要なレベルの平面で作業し、3Dは確認のみに使います。
- 大きな `.rvt` や `.ifc` は分割してインポートします。必要なレベルから先に読み込みます([[topic:import_rvt]])。
- 断面ボックスを使うと、ボックス内のみが描画されます。ボックスが小さいほどフレームは高速になります。
