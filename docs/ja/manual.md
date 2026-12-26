[English](../manual.md) | 日本語

# Tang Nano 20K の 6809 マシンの使い方

リリースを使う人向けの説明です。用意するものは、ボード、USB ケーブル、PC です。SD カードと FPGA の開発ツールは要りません。HDMI のディスプレイをつなぐと、同じコンソールがアンバーの文字で表示されます（なくても使えます）。

## 1. ボードに書き込む（最初に 1 回）

1. ボードを USB でつなぎます。Windows では、ネットにつながっていれば FTDI のドライバが自動で入ります。ボードが見つからないときは <https://ftdichip.com/drivers/> から入れてください。
2. `tn20k-gui` を起動して **Board flash…** を押し、いまのフラッシュの内容を保存するファイルを選んで書き込みます。保存したファイルは残しておいてください。同じ手順で書き戻すと、購入時の状態に戻ります。

コマンドラインでは次のとおりです。

```sh
tn20k --save-flash before.bin
tn20k --write-flash rs6809fpga_6809.fs
```

macOS と Linux では [openFPGALoader](https://github.com/trabucayre/openFPGALoader) が必要です。以後、ボードは電源を入れると 6809 マシンとして起動します。

## 2. OS を起動する

1. リリースの FUZIX は、イメージが `tn20k-gui` と同じフォルダにあれば、初めて起動したときから、ゲームを 2 台目にした状態で一覧に入っています。そのまま 3 へ進んでください。ほかの OS は、**Add…** でディスクイメージを追加します（ウィンドウにファイルを落としても構いません）。
2. 2 台目のディスクがあれば **Second disk** で選びます。
3. **Boot** を押します。マシンをリセットし、イメージに合わせて `NITROS9` か `FUZIX` を入力し、日付と時刻の質問にも答えます。

![FUZIX とゲームのディスクを起動した tn20k-gui](../tn20k-gui.png)

```sh
tn20k --disk fuzix6809-system.img --disk2 fuzix6809-games.img
tn20k --disk multicomp09-level2-tools.img --disk2 data.dsk
```

| | ウィンドウ | コマンドライン |
|---|---|---|
| イメージを変えずに試す | "Keep what the OS writes" を外す | `--discard` |
| リセット | Reset | ボードの S2 |
| 終了 | Stop、またはウィンドウを閉じる | Ctrl-] |

F1〜F12、Home、End、Ins、PgUp、PgDn と、Alt+文字は、xterm と同じコードで届きます（F1 は `ESC O P`、F9 は `ESC [ 2 0 ~`、Alt+F は `ESC f`）。Shift、Alt、Ctrl を付けた F1〜F12 も同じです（Ctrl+F9 は `ESC [ 2 0 ; 5 ~`）。使うかどうかはプログラムしだいです。

マシンのディスクは、このプログラムが受け持っています。プログラムを終えると OS も止まるので、FUZIX は先に終了処理をしてください（後述）。

OS ごとの違いは次のとおりです。

| | FUZIX | NitrOS-9 |
|---|---|---|
| リリースに入っているか | はい | いいえ。ライセンスが明示されていないため。[入手方法](README.md#ディスクイメージ) |
| システムのディスク | `fuzix6809-system.img` | Level 1 か Level 2 のイメージ |
| 2 台目のディスク | `/dev/hda2`。例：`fuzix6809-games.img` | `/d1`。2026 年 12 月 25 日以降の rs6809 で作った Level 2 のイメージが必要 |

## 3. FUZIX

FUZIX は小さな Unix です。`root` でログインします。パスワードはありません。

```text
login: root
# ls /bin /usr/bin
# df
# vi /root/memo
```

**ゲーム**は 2 台目のディスクに入っています。起動時に自動で `/usr/games` にマウントされます。

```text
# ls /usr/games
# /usr/games/startrek
```

**プログラムを書く：** 6809 用の小さな言語 [ku](https://github.com/jl1nie/turboku) のコンパイラと、そのエディタ TurboKu が入っています。

```text
# cd /usr/src/ku/examples
# tku hello.ku
```

F9 で訳し、F4 で動かします。F1 でキーの一覧が出て、Alt+X で終わります。エディタを使わないときは `ku hello.ku`、続けて `./hello` です。コンパイラは ku で書かれていて、ソースもディスクにあります。`sh /usr/src/ku/selfhost.sh` で、コンパイラが自分自身を 2 回訳して比べます（SD カードで 17 分）。`sh /usr/src/ku/race/race.sh` は、6 つのプログラムをその場で訳し、同じものを GCC で訳した版と競走させます。詳しくは[デモの手順](https://github.com/jl1nie/turboku/blob/main/DEMO.md)へ。v0.1.2 までのイメージには ku が入っていません。

**止める前やリセットする前には**、終了処理をします。

```text
# reboot
```

`CamelForth` がもう一度表示されたら、2 台とも、すべてディスクに書かれています。そのあとプログラムが FUZIX をもう一度起動するので、ログインの表示までに Stop を押してください。

**終了処理をせずに止めたときは**、次の起動でディスクの点検が始まり、質問が出ます。2 回とも `y` と Enter で答えます。

```text
Filesystem was not cleanly unmounted.
Device 0 has fsize = 16384 and isize = 128. Continue? y
Rebuild free list? y
```

1 分ほどかかり、終わると自動で起動し直します。2 台目のディスクも、日付と時刻の質問のあとに同じように点検されます。こちらは起動し直さず、そのまま続きます。

`fuzix6809-games.img` をコピーすれば、自分のファイル用のディスクとしても使えます。2 台目に選ぶと、同じく `/usr/games` に入ります。

v0.1.1 までのイメージは、2 台目を自動ではマウントしません。ログインしてから `mount /dev/hda2 /usr/games` を実行してください。

中身は FUZIX の Multicomp09 版で、変更は 4 点です。メモリ配置の切り替え中に割り込みが入っても暴走しないこと、`reboot` が動くこと、端末の設定をこのコンソールに合わせたこと、2 台目のディスクを起動時にマウントすることです。変更点と作り方は [fuzix6809/](../../fuzix6809) にあります。FUZIX のゲームのうち、フリーソフトでないものと、ライセンスの記述がないものは外しています。

## 4. NitrOS-9

```text
OS9:dir /dd/cmds
OS9:basic09
```

プログラムは Ctrl-E で止まります。行エディタ `edit` の使い方と BASIC09 のデモは [README](README.md) にあります。

**自分のファイル用のディスク：** システムのディスクは 720KB しかありません。**New…** で 4MB の空のディスクを作り（コマンドラインでは `tn20k --new-disk data.dsk`）、2 台目に選びます。

```text
OS9:makdir /d1/WORK
OS9:copy /dd/SOURCES/mandel.c /d1/WORK/mandel.c
OS9:dir /d1/WORK
OS9:free /d1
```

Level 1 のイメージと、以前に作った Level 2 のイメージには `/d1` がありません（`ERROR #221` になります）。rs6809 で `python3 scripts/build-level2-disk.py --tools` を実行し、Level 2 のイメージを作り直してください。古いイメージは上書きされるので、必要なファイルは先に取り出しておきます。自分のファイルを `/d1` に置いておけば、システムを作り直しても消えません。

**Files** では、NitrOS-9 のイメージの中を見たり、PC との間でファイルをコピーしたりできます。2 台目のディスクでも使えます。先に Stop でマシンを止めてください。FUZIX のディスクの中は見られません。

## 5. うまくいかないとき

| 症状 | 確認すること |
|---|---|
| "the board does not answer" と出る | もう一度試します。直らなければ、ボードの USB ケーブルを抜いて挿し直します（ボードの USB チップが止まることがあります）。それでもだめなら、書き込みが済んでいるか、ほかのプログラムがポートを使っていないかを確認します |
| ボードが見つからない | FTDI のドライバ、USB ケーブル（充電専用のものがあります）、`tn20k --list` の表示 |
| `FUZIX` や `NITROS9` が入力されても起動しない | このマシン用のイメージではありません。一覧に "boots" と出るものを使います |
| PC のプログラムを閉じたら画面が止まった | ディスクを待っています。起動し直してください |
| ICE を使いたい | プログラムの実行中に `rs6809 --fpga tcp:127.0.0.1:6820 --ice` |
