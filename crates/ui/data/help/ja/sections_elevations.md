# 断面と立面
@tags 断面, 立面, 切断, ファサード, section, elevation, cut, facade
@context arch.section view.section view.elevation view.section_here view:section
@commands arch.section view.section view.elevation view.section_here
@see views_3d sheets levels

断面は、平面上の線に沿ったモデルの正確な切断を示し、切断面の向こうに見える線も表示します。立面は方位ごとに作成されます。

## steps
1. 断面:`SN`([[cmd:view.section]])または [[cmd:arch.section]] - 平面で3回クリックします。線の始点、終点、そして奥行きと視線の向きです。
2. ビューはタブとプロジェクトブラウザに開きます。
3. 4方向の立面を一度に作成:`EV`([[cmd:view.elevation]])。
4. 非表示と分離表示は、平面と同様に断面でも機能します([[topic:visibility]])。
5. 断面をシートに配置します([[topic:sheets]])。

## keys
- `SN` - 断面、`EV` - 立面
- `Ctrl+1` - 平面に戻る

## tips
- 断面は正確なジオメトリから作成されるため、壁の層、開口、床は施工どおりに表示されます。
- 断面での寸法と高さ寸法は、同じ `DI`、`SE` です([[topic:dimensions]])。
