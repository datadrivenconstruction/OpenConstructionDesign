# 警告とチェック
@tags 警告, エラー, チェック, 問題, ステータス, warnings, errors, checks, issues, status
@context view.warnings mgr.warnings panel.issues
@commands view.warnings mgr.warnings panel.issues data.check
@see checks_compare clash import_ifc

エディタはモーダルダイアログで作業を妨げません。問題は警告ウィンドウにまとめられ、ステータスバーに合計が表示されます(✓、⚠ N、✖ N)。

## steps
1. ステータスバーのチェックカウンタをクリックするか、[[cmd:view.warnings]](`WG`)を開きます。
2. リストはタイプ別にグループ化されます。閉じていない部屋、孤立した関連付け、インポートの警告などです。
3. 項目をクリックすると、問題のある要素が選択され、ビューがその位置に移動します。
4. 原因を修正します。再計算後、項目は消えます。
5. 発行前に、カウンタがクリアであること、または指摘事項が意図したものであることを確認します。

## keys
- `WG` - 警告ウィンドウ
- `Esc` - ウィンドウを閉じる

## tips
- 各メッセージには、何が起きたか、なぜか、どうすればよいかが記載されています。
- コマンドラインのメッセージフィードには、最近のイベントが表示されます(「壁4枚を作成、コーナー3か所を結合」)。
- IFCと `.rvt` のインポート警告:[[topic:import_ifc]]。
