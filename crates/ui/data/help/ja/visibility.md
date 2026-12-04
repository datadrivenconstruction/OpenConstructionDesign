# 表示設定とビューのグラフィックス
@tags 表示, 非表示, 分離表示, フィルタ, ビューテンプレート, グラフィックス, visibility, hide, isolate, filters, view template, graphics
@context mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@commands mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@see big_files section_box selection

表示設定はビューごとです。要素の一時的な非表示や分離表示、カテゴリの非表示、フィルタの設定、ビューテンプレートの適用ができます。モデルは変更されず、見え方だけが変わります。

## steps
1. 要素を選択して `HH`([[cmd:mod.hide]])で非表示にするか、`HI`([[cmd:mod.isolate]])でその要素だけを残します。
2. カテゴリ全体を非表示:`HC`([[cmd:view.hide_cat]])。
3. [[cmd:mod.reveal]](`HR`)ですべてを元に戻します。非表示または分離表示の間、ビューには枠とバッジが表示されます。バッジの×印でもリセットできます。
4. ビューで非表示を恒久的にするには、適用します:[[cmd:mod.apply_hide]](`HA`)。
5. ルールに基づくグラフィックス([[cmd:view.filters]])、ビューテンプレート([[cmd:view.template]])、詳細レベル([[cmd:view.detail_level]])、細線([[cmd:view.thin_lines]])。

## keys
- `HH` - 非表示、`HI` - 分離表示、`HR` - すべて表示
- `HA` - ビューに適用

## tips
- 非表示と分離表示は、平面、断面、立面、3Dで機能します。ドアや窓は、ホストと一緒にのみ表示されます。
- 分離表示は、大きなモデルの主要なツールです:[[topic:big_files]]。
- 非表示の要素も、集計表と書き出しには含まれます。削除されたわけではありません。
