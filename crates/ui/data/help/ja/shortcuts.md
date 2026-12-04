# ショートカットとニーモニック
@tags ショートカット, ニーモニック, キーマップ, ホットキー, 配列, shortcuts, mnemonics, keymap, hotkeys, layout
@context mgr.keymap app.repeat
@commands mgr.keymap app.repeat app.where_is
@see command_palette interface

コマンドは、続けて入力する2文字のラテン文字(ニーモニック)または `Ctrl` の組み合わせで呼び出します。1文字だけでコマンドが起動することはないため、競合は起こりません。

## steps
1. ビューにフォーカスして2文字を入力します:`WA` - 壁、`DO` - ドア、`MV` - 移動。文字間のタイムアウトは0.8秒です。
2. 他のキーボード配列でも、同じ物理キーで動作します。
3. 最初の文字はステータスバーに表示されます。コマンド内では、1文字のキーがステップのオプションです(`Tab`、`Space`、`C`、`A`)。
4. Ctrlの組み合わせ:`Ctrl+Z` 元に戻す、`Ctrl+Y` やり直し、`Ctrl+K` パレット、`Ctrl+E` XLSXへ書き出し、`Ctrl+A` すべて選択、`Ctrl+3` 3D、`Ctrl+0` 全体表示。
5. キーマップウィンドウ `KS`([[cmd:mgr.keymap]])に、すべてのショートカットが一覧表示されます。
6. コマンドは分かるがキーを忘れた場合は、[[topic:command_palette]]を使います。

## keys
- `Ctrl+Z` / `Ctrl+Y` - 元に戻す / やり直し
- `Ctrl+K` - パレット
- `Ctrl+0` - 全体表示、`Ctrl+3` - 3D、`Ctrl+PageUp/PageDown` - レベル
- `Esc` - 1つ戻る

## tips
- ニーモニック表は、一意性とシステムのショートカットとの競合について検証されています。
- 各コマンドのニーモニックは、パレットとリボンのツールチップに表示されます。
