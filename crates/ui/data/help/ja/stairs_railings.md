# 階段、手すり、スロープ
@tags 階段, 手すり, ランプ, スロープ, stair, railing, handrail, ramp
@context arch.stair arch.railing arch.ramp
@commands arch.stair arch.railing arch.ramp
@see levels floors openings_shafts

階段は2つのレベルをつなぎます。手すりは踏面と踊り場に沿って作成されます。スロープは、指定した勾配を持つ傾斜面です。

## steps
1. `ST`([[cmd:arch.stair]])と入力し、段の始点、次に終点をクリックします。プレビューに「蹴上げ N、M段」と表示されます。
2. オプションバーで、下端と上端のレベル、幅、基準線(中央 / 左 / 右)を設定します。「自動手すり」を選ぶと、同じ手順で両側に手すりが作成されます。
3. 蹴上げの数はレベル間の高さから算出されます。踏面は0.28 mです。
4. 単独の手すり - `RL`([[cmd:arch.railing]]):パスの点をクリックして `Enter` を押すか、「ホストを選択」を使って階段をクリックします。
5. スロープ:`RA`([[cmd:arch.ramp]])。
6. 階段の上の床の穴は、シャフト `SH` で開けます([[topic:openings_shafts]])。

## keys
- `ST` - 階段、`RL` - 手すり
- `Enter` - 手すりのパスを確定、`Esc` - 終了

## tips
- 先にレベルを作成します。階段は既存の2つのレベルをつなぎます([[topic:levels]])。
