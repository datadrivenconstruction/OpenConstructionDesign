# インターフェースとパネルレイアウト
@tags インターフェース, レイアウト, ワークスペース, パネル, interface, layout, workspace, panels
@context ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5 view.ui ui.layout.back
@commands ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5
@see interface shortcuts

既成のインターフェースは5つあります。「クラシックリボン」、「コンテキスト」、「平面 + 3D」、「フォーカス」、「モデル + 表」です。作業に合わせて、1つのキー操作で切り替えられます。

パネルは `Ctrl+B`(プロジェクトブラウザ)、`Ctrl+Alt+B`(プロパティ)、`Ctrl+Alt+I`(チェック)でレールに折りたたまれます。`Ctrl+Shift+F1` でモデルビュー以外をすべて非表示にします。幅の狭いウィンドウ(1280 px未満)では、プロパティは自動的にレールに折りたたまれ、余裕ができると元に戻ります。

## steps
1. `Ctrl+Alt+1`...`Ctrl+Alt+5` を押してインターフェースを選択します([[cmd:ui.layout.set.1]] - [[cmd:ui.layout.set.5]])。
2. 順に切り替え:`Ctrl+Alt+L`([[cmd:ui.layout.next]])で次へ、`Ctrl+Alt+Shift+L`([[cmd:ui.layout.prev]])で前へ。
3. 「平面 + 3D」はボリュームを確認しながらの作図に、「モデル + 表」はデータ作業に適しています。「フォーカス」は余分なものをすべて取り除きます。
4. インターフェースの設定 - [[cmd:ui.layout.settings]]:密度、パネル、リボン。
5. 複数のビューをタブで開けます。選択はビュー間で共有されます。

## keys
- `Ctrl+Alt+1`...`5` - インターフェース
- `Ctrl+Alt+L` / `Ctrl+Alt+Shift+L` - 次 / 前

## tips
- 選択はタイル表示のビュー間で同期されます。平面、3D、表を並べて表示できます。
- 選択したインターフェースは、起動をまたいで記憶されます。
