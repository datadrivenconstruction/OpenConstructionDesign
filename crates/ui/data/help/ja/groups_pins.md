# グループとピン留め
@tags グループ, ピン, ロック, group, pin, lock
@context mod.group mod.ungroup mod.pin mod.unpin
@commands mod.group mod.ungroup mod.pin mod.unpin
@see modify selection

グループは要素を結合し、一緒に移動・コピーできるようにします。ピン留めは、要素を誤った移動から保護します。

## steps
1. 要素を選択して `Ctrl+G`([[cmd:mod.group]])を押すと、グループが作成されます。
2. グループは1つの単位として移動・コピーされます(`MV`、`CO`)。
3. グループ解除 - `Ctrl+Shift+G`([[cmd:mod.ungroup]])。
4. ピン留め - `PN`([[cmd:mod.pin]]):要素は誤って移動や削除ができなくなります。
5. ピン解除 - `UP`([[cmd:mod.unpin]])。
6. ピン留めされた項目は選択フィルタで確認できます:`SX`([[topic:selection]])。

## keys
- `Ctrl+G` - グループ化、`Ctrl+Shift+G` - グループ解除
- `PN` - ピン留め、`UP` - ピン解除
- `Ctrl+Z` - 元に戻す

## tips
- 通り芯、レベル、アンダーレイは、設定した直後にピン留めします。
- グループは、各階で繰り返される標準的なディテールに適しています。
- ピン留めしても、要素のパラメータは変更できます。
