# フォームの面から要素を作成
@tags 面から, マス階, 面から壁, 面からスラブ, by face, mass floors, wall by face, slab by face
@context mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@commands mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@see masses walls floors roofs curtain_walls

フォームから実際の建築要素を作成できます。垂直面には壁とカーテンウォール、水平面には床、上面には屋根です。面のラベルで関連付けるため、要素はフォームに追従します。

## steps
1. コマンドを実行し、3Dでフォームの面をクリックします。
2. [[cmd:mass.floors]] - 「マス階」:フォームをレベルで切断し、床面積を同時に算出します。
3. [[cmd:mass.wall_by_face]] - 垂直面をクリックします。[[cmd:mass.curtain_by_face]] はカーテンウォールを作成します。
4. [[cmd:mass.slab_by_face]] - 水平面(床)をクリックします。[[cmd:mass.roof_by_face]] - 上面または傾斜面(屋根)をクリックします。
5. フォームを変更する(`Push/Pull`、オフセット)と、壁と床が再構築されます。
6. 面がなくなった場合、要素は警告付きで残ります。関連付けをやり直します。

## keys
- `Enter` - 適用
- `Esc` - 終了
- `Ctrl+Z` - 元に戻す(関連付けの連鎖を含む)

## tips
- フォームを削除すると、関連付けられた要素は連鎖的に処理されます。元に戻すと、すべて復元されます。
- 壁と床の層は、選択したタイプから決まります:[[topic:wall_layers]]。
- 素早い案の検討に便利です。建物を描き直さずにマスを変更できます。
