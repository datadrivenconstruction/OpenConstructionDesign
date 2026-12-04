# コンポーネント:家具と設備機器
@tags コンポーネント, 家具, 設備機器, ファミリ, 器具, component, furniture, equipment, family, fixture
@context arch.component sel:comp
@commands arch.component mod.change_type mgr.library
@see families doors_windows

コンポーネントは、ライブラリから配置できる要素(家具、衛生器具、設備機器)です。床上または壁面(反転配置を含む)に配置できます。

## steps
1. `CM`([[cmd:arch.component]])と入力します。
2. オプションパネルでファミリとタイプを選択します([[topic:families]])。
3. 配置先にカーソルを合わせると、プレビューに最終的なジオメトリが表示されます。
4. `Space` でコンポーネントを90度回転します。`Tab` でスナップ(壁、床、通り芯)を切り替えます。
5. クリックして配置します。コマンドは継続するので続けて配置でき、`Esc` で終了します。コンポーネントにはライブラリ内のファミリが必要です。ない場合はツールが通知します。
6. 選択したコンポーネントには回転と移動のグリップがあります。タイプの変更は `CY`([[cmd:mod.change_type]])です。

## keys
- `CM` - コンポーネント
- `Space` - 90度回転
- `Tab` - スナップ、`Esc` - 終了
- `CY` - タイプ変更

## tips
- コンポーネントは、クエリと集計表の「コンポーネント」カテゴリに属します。
- 必要なものが見つからない場合は、ファミリをライブラリに読み込みます([[cmd:mgr.library]])。
