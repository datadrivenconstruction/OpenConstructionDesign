# パラメータ
@tags パラメータ, プロパティ, プロジェクトパラメータ, フィールド, parameters, properties, project parameters, fields
@context mgr.params mgr.project_params
@commands mgr.params mgr.project_params mgr.types
@see families query_bulk schedules

パラメータは、寸法、マテリアル、符号などの要素データを保持します。ファミリパラメータはタイプに属し、プロジェクトパラメータは多数のカテゴリに共通のフィールドを一度に追加します。

## steps
1. 要素を選択すると、プロパティパネルにそのパラメータがインスタンスとタイプに分けて表示されます。
2. タイプパラメータは [[cmd:mgr.params]] ウィンドウ(`PA`)で編集します。変更はそのタイプのすべての要素に適用されます。
3. カテゴリ共通のパラメータ(例:「耐火性能」)は [[cmd:mgr.project_params]](`PJ`)で作成します - 名前、データタイプ、カテゴリを指定します。
4. 新しいパラメータは、集計表、フィルタ、クエリですぐに使用できます。
5. 値は、プロパティ、集計表、または `.xlsx` による一括入力で設定します([[topic:xlsx_sync]])。
6. 条件指定や一括編集には [[topic:query_bulk]] を使います。

## keys
- `PA` - ファミリパラメータ、`PJ` - プロジェクトパラメータ
- `Ctrl+Z` - 元に戻す

## tips
- データタイプ(数値、長さ、テキスト、はい/いいえ)は最初に選びます。後から変更するのは困難です。
- タイプの編集は、元に戻す操作1回にまとめられます。
