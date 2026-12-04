# IFCの読み込み
@tags IFC, IFCZIP, 読み込み, インポート, データ交換, BIM, import, exchange
@commands file.open mgr.links data.export_ifc
@see import_rvt export linked_models

IFCはオープンなデータ交換形式です。エディタはIFC2X3、IFC4X1/X2/X3とIFCZIPアーカイブを読み込みます。ジオメトリを持つ製品は、ネイティブ要素または編集可能なメッシュになります。

## steps
1. `Ctrl+O`([[cmd:file.open]])または「ファイル > インポート...」でファイルを開き、`.ifc` または `.ifczip` を選択します。
2. ファイル全体が1つの操作としてまとめて読み込まれます(`Ctrl+Z` 1回で取り消せます)。「インポート」ウィンドウのレポートに、作成された内容が一覧表示されます。
3. レポートには、レベル、壁、開口、床、部屋、通り芯、カーテンウォール、コンポーネントの数が表示されます。変換されなかった種類は「未変換: 種類 xN」と一覧表示されます。
4. ファイルにレベルがない場合は、既定のレベルが作成されます。このビルドでは、再度読み込んでも要素は更新されません。
5. レポートと警告ウィンドウを確認します([[topic:warnings]])。
6. IFCを読み取り専用のバックグラウンドとして保持するには、リンクモデルとして追加します:[[topic:linked_models]]。

## keys
- `Ctrl+O` - 開く / インポート

## tips
- IFCの書き出し:[[topic:export]]。
