# 機器と器具
@tags 機器, 器具, 照明, コンセント, 吹出口, equipment, fixture, light, outlet, air terminal
@context mep.equipment mep.terminal mep.fixture mep.device mep.light
@commands mep.equipment mep.terminal mep.fixture mep.device mep.light mep.connect
@see mep mep_systems components

デバイスはコンポーネントと同様に配置しますが、ルートを接続するコネクタを持ちます。

## steps
1. 機器 - `ME`([[cmd:mep.equipment]]):コンポーネントとして配置します([[topic:components]])。
2. 吹出口、器具、電気デバイス、照明:[[cmd:mep.terminal]]、[[cmd:mep.fixture]]、[[cmd:mep.device]]、[[cmd:mep.light]]。
3. オプションバーでタイプを選び、位置をクリックします。`Space` で90度回転します。
4. ルートをデバイスのコネクタに接続します:`CN`([[cmd:mep.connect]])。
5. すべてを系統にまとめます:[[topic:mep_systems]]。

## keys
- `ME` - 機器
- `Space` - 90度回転

## tips
- 新しいファミリはライブラリから読み込みます([[topic:families]])。
