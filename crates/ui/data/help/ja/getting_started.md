# はじめに
@tags 開始, チュートリアル, サンプル, 初心者, はじめに, start, tutorial, sample, beginner, getting started, onboarding
@context help.tutorial help.sample help.whats_new
@commands help.tutorial help.sample help.whats_new app.help app.palette
@see interface walls doors_windows schedules export

始める最も早い方法は、インタラクティブなチュートリアル「はじめに」([[cmd:help.tutorial]])です。インターフェース、壁、ドアと窓、部屋の輪郭からの壁と元に戻す操作、レベルと屋根、寸法とビューの、6つの短いレッスンで構成されています。先に完成したモデルを見たい場合は、サンプルの2階建て住宅を開きます([[cmd:help.sample]])。

ヘルプはいつでも利用できます。`F1` で、作業中のツール、選択中の要素、現在のビューに対応するトピックが開きます。

## steps
1. [[cmd:help.tutorial]] を開始し、ガイドに従います。手順は自動的にチェックされます。
2. 壁を描きます。`WA`([[cmd:arch.wall]])と入力して点をクリックし、`Enter` でチェーンを終了、`Esc` でコマンドを終了します。詳細:[[topic:walls]]。
3. ドアと窓を配置します。`DO` と `WN` を入力し、壁にカーソルを合わせてクリックします([[topic:doors_windows]])。
4. レベル、床、部屋、屋根を追加します:[[topic:levels]]、[[topic:floors]]、[[topic:rooms_areas]]、[[topic:roofs]]。
5. 3D(`Ctrl+3`)と断面を開きます([[topic:views_3d]]、[[topic:sections_elevations]])。
6. 「モデル + 表」インターフェース(`Ctrl+Alt+5`)で集計表を確認します:[[topic:schedules]]。ファイル交換:[[topic:export]]。
7. 間違えた場合は `Ctrl+Z` を押します。すべての操作は元に戻せます。[[topic:undo_history]]を参照してください。

## keys
- `F1` - コンテキストヘルプ
- `Ctrl+K` - パレット:コマンド名の任意の単語を入力
- `Esc` - 1つ戻る、またはコマンドを終了
- `Ctrl+Z` / `Ctrl+Y` - 元に戻す / やり直し

## tips
- コマンドは、0.8秒以内に続けて入力する2文字のラテン文字で呼び出します(`WA`、`DO`)。他のキーボード配列でも、同じ物理キーで動作します。
- サンプル住宅は、あらゆるカテゴリの要素があるため、集計表とクエリを学ぶのに適しています。
- このバージョンでの変更点:[[cmd:help.whats_new]]。
