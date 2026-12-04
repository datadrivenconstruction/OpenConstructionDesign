# 壁のプロファイルと上端の接続
@tags プロファイル, 壁の上端, 屋根に接続, 切妻, 壁の下端, profile, wall top, attach to roof, gable, wall base
@context ctx.wall.profile ctx.wall.attach ctx.wall.detach
@commands ctx.wall.profile ctx.wall.attach ctx.wall.detach mod.wall_edit
@see walls roofs floors levels

壁は長方形である必要はありません。上端を屋根、床、レベルに接続でき、立面の輪郭(妻壁、切り欠き、溝)を手動で編集できます。

## steps
1. 壁(または複数の壁)を選択します。
2. 上端または下端を接続するには、[[cmd:ctx.wall.attach]](「上端/下端を接続」)を実行し、屋根、床、レベルを選択します。
3. 上端は選択した面に追従します。屋根が変更されると、壁が再構築されます。
4. [[cmd:ctx.wall.detach]](「上端を切り離す」)で切り離します。
5. 自由な輪郭:壁を1枚選択して [[cmd:ctx.wall.profile]](「プロファイルを編集」)を実行します。長方形、切妻、勾配から開始し、プレビュー上で点をドラッグするか入力します。点を追加または削除して「適用」します。元に戻すは1ステップです。「プロファイルを削除」で長方形に戻ります。

## keys
- `Ctrl+Z` - 元に戻す

## tips
- 壁の下端は床スラブに、上端は上のスラブまたは屋根に接続できます。
- 妻壁は、勾配屋根に上端を接続して作成します([[topic:roofs]])。
