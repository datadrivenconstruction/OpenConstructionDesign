# 元に戻すと履歴
@tags 元に戻す, やり直し, 履歴, ジャーナル, undo, redo, history, journal
@context edit.undo edit.redo app.history
@commands edit.undo edit.redo app.history
@see autosave modify

すべての操作はモデルのジャーナルに書き込まれます。1つのジェスチャが1件のエントリです。元に戻すとやり直しはステップ数に制限がなく、確定した作業が失われることはありません。

## steps
1. `Ctrl+Z`([[cmd:edit.undo]])- 元に戻す。`Ctrl+Y` または `Ctrl+Shift+Z`([[cmd:edit.redo]])- やり直し。
2. 未完了のジェスチャの途中で `Ctrl+Z` を押すと、下書き(入力した点)全体が破棄されます。ジャーナルには影響しません。`Backspace` は入力した数字のみを削除します。
3. 元に戻す操作がない場合は、ステータス行にその旨が表示されます。
4. 完了した各操作は、一括操作を含め、元に戻す1ステップです。
5. `.xlsx` のインポート、タイプの変更、`->` を使ったクエリは、1ステップで元に戻せます。
6. 保存と自動保存:[[topic:autosave]]。

## keys
- `Ctrl+Z` - 元に戻す、`Ctrl+Y` / `Ctrl+Shift+Z` - やり直し
- `Backspace` - 入力した数字を消去(要素は削除されません)

## tips
- 元に戻した後に新しい操作を行うと、やり直しの分岐は破棄されます。
- 削除したものは、元に戻すことで復元できます。エディタがユーザーのファイルを自動的に削除することはありません。
