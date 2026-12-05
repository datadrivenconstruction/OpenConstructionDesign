# フォームのブーリアン演算
@tags 結合, 差し引き, 交差, ブーリアン, 切り取り, union, subtract, intersect, boolean, join, cut
@context mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@commands mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@see masses mass_by_face

ブーリアン演算は、ソリッドの加算、減算、交差を行います。結果は編集可能なままで、元のフォームは失われません。

## steps
1. コマンドを実行し、3Dでフォームを1つずつクリックします。
2. 結合 - [[cmd:mass.union]]、差し引き - [[cmd:mass.subtract]](最初に切り取られる側のフォーム、次に差し引くフォーム)、交差 - [[cmd:mass.intersect]]。
3. 2つの要素を永続的にジオメトリ結合するには [[cmd:mass.join]]、解除するには [[cmd:mass.unjoin]] を使います。
4. 結合せずに、ある要素で別の要素を切り取る - [[cmd:mass.cut]](最初に切り取る側の要素、次に切り取られる側の要素)。
5. 3Dで結果を確認します。演算後の面にはラベルが付きます。
6. すべての操作は `Ctrl+Z` 1回で取り消せます。

## keys
- `Ctrl+Z` - 元に戻す
- `Esc` - コマンドを終了

## tips
- ボイドフォーム(`mass.void`)も同じ差し引きですが、元に戻せてパラメトリックです:[[topic:masses]]。
- ブーリアンの結果は検証されます。無効なソリッドは作成されず、理由が表示されます。
- 面に作成した要素は、演算後に新しい面に引き継がれます。
