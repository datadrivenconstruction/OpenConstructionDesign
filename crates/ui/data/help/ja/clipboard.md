# クリップボード
@tags クリップボード, コピー, 貼り付け, 切り取り, clipboard, copy, paste, cut
@context edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@commands edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@see modify selection

要素をクリップボードにコピーし、他のビュー、レベル、プロジェクトに貼り付けられます。貼り付けでは相対位置が維持されます。

## steps
1. 要素を選択します。
2. コピーは `Ctrl+C`([[cmd:edit.copy]])、切り取りは `Ctrl+X`([[cmd:edit.cut]])です。
3. 貼り付けは `Ctrl+V`([[cmd:edit.paste]])です。プレビューがカーソルに追従するので、位置をクリックします。
4. 位置を揃えて貼り付けは `Ctrl+Shift+V`([[cmd:edit.paste_aligned]])です。他のレベルへのコピーに便利です。
5. リボンのコマンド [[cmd:mod.copy_clip]]、[[cmd:mod.cut]]、[[cmd:mod.paste]] も同じ動作です。
6. 貼り付け後、結合とレベルの拘束を確認します。

## keys
- `Ctrl+C` `Ctrl+X` `Ctrl+V`
- `Ctrl+Shift+V` - 位置を揃えて貼り付け
- `Ctrl+Z` - 元に戻す

## tips
- ビュー内でのコピーは `CO` または `Ctrl`+ドラッグが簡単です([[topic:modify]])。
- 別のレベルに貼り付けても配置は維持され、高さはレベルから決まります。
- 貼り付けは履歴の1件になります。
