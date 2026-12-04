# 設備(MEP):ルート
@tags ダクト, 配管, ケーブルトレイ, 電線管, 継手, 設備, MEP, duct, pipe, cable tray, conduit, fitting
@context mep.duct mep.pipe mep.tray mep.conduit mep.fitting ctx.mep.fitting mep.connect sel:mep
@commands mep.duct mep.pipe mep.tray mep.conduit mep.fitting mep.connect ctx.mep.fitting
@see mep_equipment mep_systems clash

ルートは、ダクト、配管、ケーブルトレイ、電線管です。3Dで、高さを持つ点から作成し、接合部と曲がりは継手で仕上げます。

## steps
1. ダクト `DT`([[cmd:mep.duct]])、配管 `PI`([[cmd:mep.pipe]])、トレイ `CT`([[cmd:mep.tray]])。
2. オプションバーでサイズ、高さ、系統を選び、ルートの点をクリックします。
3. `Enter` でルートが1件のレコードとして確定します。曲がり部の継手はモデルが追加します。
4. 電線管、手動の継手、ルートと機器の接続:[[cmd:mep.conduit]]、[[cmd:mep.fitting]]、[[cmd:mep.connect]]。
5. サイズはプロパティで変更します。
6. 系統へのグループ化と接続チェック:[[topic:mep_systems]]。

## keys
- `DT` ダクト、`PI` 配管、`CT` トレイ
- `Enter` - 確定、`Esc` - 終了

## tips
- 選択したルートで [[cmd:ctx.mep.fitting]](「継手を挿入」)を実行すると、ルートの始点から指定距離の位置に別サイズへの変径、または開放端にキャップが挿入されます。ネットワークが継手の適合を確認します。元に戻すは1ステップです。
- 構造との交差を確認します:[[topic:clash]]。
- ルートは平面と3Dに表示されます。
- 機器とターミナル:[[topic:mep_equipment]]。
