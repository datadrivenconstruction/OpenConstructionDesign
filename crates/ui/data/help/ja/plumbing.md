# 給排水: 配管と衛生器具
@tags 給排水, 水, 衛生, 排水, 配管, 衛生器具, 勾配, plumbing, drain, pipe
@commands mep.fixture mep.pipe mep.fitting mep.connect mep.system mep.route mep.check_system
@see mep mep_equipment mep_systems clash

給水、衛生、排水の系統は、衛生器具、配管、継手で作り、システムにまとめて途切れがないかをチェックします。

## steps
1. [[cmd:mep.fixture]] で衛生器具 (床排水口、給湯器、ライブラリのその他の器具) を配置します。種類を選び、点をクリックします ([[topic:mep_equipment]])。
2. `PI` ([[cmd:mep.pipe]]) で配管を敷設します。オプションバーでサイズ、高さ、システムを選び、点をクリックします。排水の勾配は各点の高さから決まります。
3. 曲がりやサイズ変更は [[cmd:mep.fitting]] で仕上げ、配管は `CN` ([[cmd:mep.connect]]) で衛生器具のコネクターにつなぎます。
4. `SY` ([[cmd:mep.system]]) で配管と器具を 1 つのシステムにまとめるか、`RU` ([[cmd:mep.route]]) でルートを自動で敷設します。
5. 接続チェック `CS` ([[cmd:mep.check_system]]) を実行します。未接続の端部と孤立した区間が見つかります。修正してもう一度チェックします。
6. 配管を構造と照合します: [[topic:clash]]。

## keys
- `PI` - 配管、`CN` - 接続
- `SY` - システム、`RU` - 自動ルート、`CS` - チェック
- `Enter` - 区間を確定、`Esc` - 終了

## tips
- 1 本の区間は 1 件のレコードです。選択して、プロパティでサイズを変更します。
- 水と衛生のシステムは、プロジェクトブラウザーに専用のグループがあります。集計表や表示フィルターで使えます ([[topic:mep_systems]])。
- 自動ルートは障害物を避けますが、最終的な形状は平面と 3D で確認してください。
- 壊れたシステムは警告の一覧に表示されます ([[topic:warnings]])。
