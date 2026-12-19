# 系統、自動ルート、チェック
@tags 系統, 自動ルート, 接続, チェック, system, auto-route, connectivity, check
@context mep.system mep.route mep.check_system
@commands mep.system mep.route mep.check_system mep.connect view.services_3d
@see mep mep_equipment clash

系統は、同じ目的(換気、暖房、給水)の機器とルートをまとめたものです。自動ルートは2点間にルートを敷設し、チェックは途切れを検出します。

## steps
1. 機器とルートを選択して `SY`([[cmd:mep.system]])を押すと、系統が作成されます。名前とタイプを設定します。
2. ルートを自動で敷設します:`RU`([[cmd:mep.route]])- 始点と終点、またはコネクタを指定します。
3. 平面と3Dで結果を確認し、必要に応じてグリップで調整します。
4. `CS`([[cmd:mep.check_system]])- 接続チェック:未接続の端部と孤立した区間を検出します。
5. 問題を修正し(`CN`、[[cmd:mep.connect]])、再チェックします。
6. 構造との干渉チェックを実行します:[[topic:clash]]。

## keys
- `SY` - 系統、`RU` - 自動ルート、`CS` - チェック
- `CN` - 接続
- `Esc` - 終了

## tips
- [[cmd:view.services_3d]] は系統をその色で、周囲の建物を淡い影として表示します。階ごとの表示もできます。同じボタンはシステムブラウザにもあります。
- 自動ルートは障害物を避けますが、最終的なジオメトリは確認します。
- 系統は、集計表と表示フィルタで使用できます。
- 途切れた系統は警告リストに表示されます([[topic:warnings]])。
