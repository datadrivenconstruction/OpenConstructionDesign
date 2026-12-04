# フォーム(マス)
@tags マス, フォーム, ボリューム, 押し出し, プッシュプル, 回転, スイープ, mass, form, volume, extrude, push pull, revolve, sweep
@context mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint sel:mass
@commands mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint
@see mass_booleans mass_by_face views_3d

「フォーム」タブは、コンセプトのボリューム設計用です。フォームは安定した面を持つソリッドで、後からその面の上に壁、床、屋根、カーテンウォールを作成します。

## steps
1. [[cmd:mass.extrude]] を実行し、平面で輪郭の点をクリックします。`Enter` で輪郭を閉じ、高さを入力します。その他の方法:[[cmd:mass.revolve]](中心、半径、高さ)、[[cmd:mass.sweep]](パス、断面サイズ)、[[cmd:mass.blend]]、[[cmd:mass.swept_blend]]。
2. ボイドフォーム [[cmd:mass.void]] は、交差するソリッドからボリュームを切り取ります。
3. 3Dで面を選択し、[[cmd:mass.push_pull]] でドラッグします。リアルタイムプレビューでドラッグするか、距離を入力して `Enter` を押します。
4. 隣接する2つの面を選び、[[cmd:mass.fillet]](丸め)の半径、または [[cmd:mass.chamfer]](面取り)の寸法を入力します。[[cmd:mass.shell]] で中空にします(開放する面を選ぶか、閉じたシェルは `Enter`、厚さを入力)。面の移動は [[cmd:mass.offset]] です。
5. 面を中央で分割し([[cmd:mass.split_face]])、次のマテリアルで塗ります([[cmd:mass.paint]])。
   平らな面の上に直接輪郭を描くには [[cmd:mass.push_region]] を使います(面が作業平面になります。最初の角をクリックするか、最後の角をダブルクリックし、高さを入力)。面の傾斜は [[cmd:mass.draft]] で行います(角度を入力。水平面が中立面になります)。
   フリーフォーム:[[cmd:mass.freeform]] は、平面上の2つの角にわたって滑らかな曲面を張ります(立ち上がりを入力)。3Dで選択し、[[cmd:mass.panelize]] ではパネルサイズ、[[cmd:mass.surface_shell]] では屋根の厚さ、[[cmd:mass.thicken]] ではシェルの厚さを入力します。
6. 次の手順:ブーリアン演算([[topic:mass_booleans]])と、面からの要素作成([[topic:mass_by_face]])。

## keys
- 3Dの `Push/Pull`:面をドラッグするか距離を入力
- `Enter` - 適用、`Esc` - キャンセル
- `Ctrl+Z` - 元に戻す、`Ctrl+3` - 3D

## tips
- 面には安定したラベルがあります。面に作成した要素は、フォームを変更しても追従します。
- 面がなくなった場合、要素は消えずに警告付きで「孤立」状態になります。
- ボリュームと面積の算出には集計表を使います([[topic:schedules]])。
