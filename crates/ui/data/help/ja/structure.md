# 構造要素
@tags 基礎, 布基礎, べた基礎, ブレース, 鉄筋, 梁システム, 構造, footing, strip footing, raft, brace, rebar, beam system, structure
@context str.footing str.strip_footing str.raft str.brace str.beam_system str.rebar str.analytical
@commands str.footing str.strip_footing str.raft str.brace str.beam_system str.rebar str.analytical str.wall str.slab
@see columns_beams grids floors

「構造」タブには、耐力要素(壁とスラブ、柱と梁、基礎、ブレース、配筋、解析モデル)がまとめられています。

## steps
1. 現在利用可能:耐力壁 `SW`([[cmd:str.wall]])、柱と梁([[topic:columns_beams]])、通り芯([[topic:grids]])、スラブ開口 `SO`([[topic:openings_shafts]])。
2. 独立基礎 `FT`([[cmd:str.footing]]):柱または点をクリックし、`Space` で回転します。布基礎 `SF`([[cmd:str.strip_footing]])は壁に沿って、または2点で作成します。べた基礎 `FR`([[cmd:str.raft]])は輪郭で作成します。すべての柱の下に一度に作成するには [[cmd:str.footing_all]] を使います。
3. 梁システム `BS`([[cmd:str.beam_system]])は輪郭で作成し、`Space` で梁の方向を設定します。ブレース `BR`([[cmd:str.brace]])とトラス([[cmd:str.truss]])は2点で作成します。ダイアグリッド、グリッドシェル、ケーブルネット([[cmd:str.gridshell]])は平面の2つの角を指定します。内接円上のドーム、長辺に沿ったボールト、鞍形、または平坦なグリッドが作れ、オプションで立ち上がり、分割数、パターン、断面を設定します。
4. 配筋 `RB`([[cmd:str.rebar]]):柱、梁、壁、スラブ、基礎を(平面または3Dで)選択し、主筋(下端、上端、側面、隅、外周、直線、L型またはU型、フック90/135/180°)、スターラップ(固定本数、最大間隔、間隔、端部の密配筋)、または2層メッシュ(面ごとの間隔と方向)を選択します。「かぶり」タブで面ごとのかぶりを設定します。鉄筋はホストの編集に追従し、ホストの範囲で切り取られます。曲げ加工表([[cmd:str.rebar_schedule]])は、フックを含む長さと重量を含む符号を一覧表示し、CSVに書き出せます。集計表のタブとしても利用できます。[[cmd:str.rebar_delete]] は、選択した鉄筋セット、または選択したホストのすべての鉄筋を削除します。[[cmd:str.rebar_host]](またはプロパティの「別のホスト…」)は、選択したセットを移動またはコピーします。新しいホストを選択し、`Enter` で移動、`Ctrl+Enter` でコピーします。鉄筋は新しいホストのかぶりを引き継ぎます。ホストが小さすぎる場合は拒否され、理由が示されます。
5. 解析モデル `AN`([[cmd:str.analytical]])は、構造の柱、梁、ブレース、壁、スラブから生成されます。5 cm以内の節点は統合され、部材は節点で分割され、基礎が支点になります。ウィンドウには問題(自由端、近接した節点、短い部材、支持されていない部分)が一覧表示され、選択した要素の固定 / ピン端部解放と端部オフセットを設定でき、JSONを書き出せます([[cmd:str.analytical_export]])。IFC書き出しでは、鉄筋と構造解析モデルが書き込まれます。

## keys
- `SW` - 耐力壁、`SO` - スラブ開口
- `Tab` - スナップ、`Esc` - 終了

## tips
- 柱と梁:[[topic:columns_beams]]。通り芯はスナップの基準になります:[[topic:grids]]。
- 耐力要素は干渉チェックの対象になります([[topic:clash]])。
