# タグ、文字、引出線、番号付け
@tags タグ, 文字, 引出線, 番号付け, 注釈, tag, text, leader, numbering, annotation
@context ann.tag ann.tag_all ann.text ann.number ann.leader
@commands ann.tag ann.tag_all ann.text ann.number ann.leader
@see dimensions rooms_areas schedules

注釈は、ビュー内の要素に名称などを付けます。タグは要素のパラメータ(タイプ、番号、面積)を表示し、文字は手入力し、引出線は要素を指し示します。

## steps
1. 1つの要素にタグ付け:`TG`([[cmd:ann.tag]])- ドア、窓、壁、部屋をクリックします。タグは先頭部分でドラッグでき、`Delete` で削除できます。
2. すべてにタグ付け:`TA`([[cmd:ann.tag_all]])- カテゴリを選択します。ダイアログに追加されるタグの数が表示されます。
3. 番号付け:`NU`([[cmd:ann.number]])- クリックするたびに、要素に次の番号(+1)が付きます。1クリックが元に戻す1ステップです。
4. 自由な文字(`TX`、[[cmd:ann.text]])と引出線(`LD`、[[cmd:ann.leader]]):位置をクリックし、ビュー内で直接複数行を入力します。`Ctrl+Enter` または枠外のクリックで確定します。選択した文字をもう一度クリックすると、編集が再開されます。
5. タグの文字はパラメータから取得されます。プロパティで変更すると、タグも更新されます。

## keys
- `TG` タグ、`TA` すべてにタグ付け、`NU` 番号付け
- `Delete` - カーソル下のタグを削除、`Esc` - 終了

## tips
- 番号が空のタグは「?」と表示されます。
- タグはビューに属します。別の平面では、個別に配置する必要があります。
