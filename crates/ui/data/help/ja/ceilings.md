# 天井
@tags 天井, 吊り天井, 開口, ceiling
@context arch.ceiling arch.ceiling_opening
@commands arch.ceiling arch.ceiling_opening
@see rooms_areas floors openings_shafts

天井は、レベルから指定の高さに配置される、層構成を持つ平面要素です。通常は部屋の輪郭から作成します。

## steps
1. `CG`([[cmd:arch.ceiling]])と入力します。
2. 閉じた壁のループの内側をクリックします(輪郭は自動的に拾われ、カーソル下のループが強調表示されます)。または点で輪郭を描きます。最初の点の近くをクリックすると閉じます。
3. オプションバーで天井タイプとレベルからの高さを選択します(既定は2.7 m)。
4. 手描きの輪郭は `Enter` で確定します(3点以上)。
5. 天井の穴(点検口、照明、シャフト)は [[cmd:arch.ceiling_opening]] で、輪郭を描いて作成します。
6. 断面で天井を確認します。天井は自身の高さに表示されます。

## keys
- `CG` - 天井
- `Enter` - 確定、`Esc` - 入力した点を消去、もう一度 `Esc` で終了
- `Backspace` - 最後の点を削除
- `Ctrl+Z` - 元に戻す

## tips
- シャフトは通過する天井を自動的に切り欠きます([[topic:openings_shafts]])。
- 天井の高さはプロパティで変更します。複数を選択すれば、共通の値を一括で変更できます。
