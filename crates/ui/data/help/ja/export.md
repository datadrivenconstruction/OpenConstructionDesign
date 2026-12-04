# 書き出し:IFC、glTF、STL、OBJ、PDF、xlsx
@tags 書き出し, エクスポート, IFC, glTF, PDF, xlsx, データ交換, export, exchange
@context data.export_ifc data.export_gltf
@commands data.export_ifc data.export_gltf data.export_pdf data.export_xlsx
@see printing xlsx_sync import_ifc

モデルはオープンな形式で書き出せます。BIMツール間の交換にはIFC、表示とビジュアライゼーションにはglTF、シートにはPDF/SVG、集計表には `.xlsx` を使います。

## steps
1. IFC:`IF`([[cmd:data.export_ifc]])- バージョンと範囲(プロジェクト全体または選択)を指定します。
2. glTF:`XG`([[cmd:data.export_gltf]])- 全レベルのモデル全体を、要素IDとプロパティをノードの extras に含めて書き出します。3Dビューで非表示またはカットされている内容も書き出されます。
   STL:`XS`([[cmd:data.export_stl]])とOBJ:`XO`([[cmd:data.export_obj]])- モデル全体または選択を、メートルまたはミリメートルで書き出します。OBJは隣に `.mtl` ファイルを書き出し、要素ごとにIDを名前とするグループを作成します。
3. シートをPDF/SVGへ:`XP`([[cmd:data.export_pdf]])- [[topic:printing]]。
4. スプレッドシート:メニュー「ファイル > XLSXへ書き出し...」および集計表メニューの「.xlsx 書き出し」- [[topic:xlsx_sync]]。
5. 保存ダイアログでファイル名を指定します。結果はステータス行に表示されます。
6. 確認するには、結果を他社のビューアで開くか、再度インポートします([[topic:import_ifc]])。

## keys
- `XP` - PDF/SVG

## tips
- 引き渡しの前に警告チェックを実行します:[[topic:warnings]]。
- 壁、開口、床、部屋、カーテンウォールは、ネイティブのIFCクラスとして書き出されます。
