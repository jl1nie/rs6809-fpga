[English](../../README.md) | 日本語

# rs6809-fpga

[rs6809](https://github.com/jl1nie/rs6809) の機械を Sipeed Tang Nano 20K（Gowin GW2AR-18）で動かし、rs6809 の ICE から FPGA 上の実 CPU をデバッグする。

| 機械 | CPU | メモリ | 装置 | ソフト |
|---|---|---|---|---|
| Multicomp09 互換 | cpu09p（6809、デバッグ用ポート付き） | ブート ROM 8KB、Multicomp MMU の先に SDRAM の RAM 1MB | 6850 ACIA（コンソール：USB シリアルと HDMI の 80x25 アンバー文字画面）、SD 制御、50Hz タイマー | NitrOS-9 Level 1 と Level 2（1MB）、FUZIX 0.5（うち 512KB を使用）。ディスクは USB 経由で PC 上、または SD カード |
| Tiny68K 互換 | fx68k（68000）、8MHz | SDRAM の RAM 8MB、ブート ROM `$FF0000` | MC68681 DUART（コンソール、GPIO に 2 本目）、SD カード上の IDE レジスタ | FUZIX 0.5（8MB 用に作ったカーネル）、CP/M-68K 1.3 |

rs6809 の機械モデル（`src/machine.rs`、`src/m68k/tiny68k.rs`）が仕様で、ハードウェアがそれに合わせる。計画は [docs/PLAN.md](../PLAN.md)、レジスタ表は [spec-6809.md](../spec-6809.md)、[spec-68k.md](../spec-68k.md)（英語）。

## 状況

シミュレーション（Verilator。SDRAM と 4 ビットモードの SD カードのモデルを付け、ビットストリームと同じ RTL を動かす）で確認済み：

- 6809：CamelForth → キットの SD イメージから NitrOS-9 Level 1 → BASIC09、`RUN test` で `42`。
- 6809：rs6809 の Level 2 ディスク（`scripts/build-level2-disk.py`）から NitrOS-9 Level 2 → `mfree` が `$FFFFF`、空き 952k（rs6809 の `--ram-kb 1024` と同じ）。ゲスト上の Microware C で `cc1 hello.c` をコンパイルし、実行すると `Hello from C: 42`（`make test6809l2`）。
- 68000：ブート ROM → 8MB 用に作った FUZIX 0.5 カーネル（`8192KiB total RAM, 8094KiB available to processes`）→ `login: root` でシェル。スロット 1 から CP/M-68K 1.3 → `A>`、`DIR`。
- 68000：DUART チャンネル B の FUZIX 2 端末目（`/dev/tty2`）で `login: root`、`ps` がシェルを `tty2` に表示（`make test68k-tty2`）。
- 6809：HDMI の映像。シミュレーションの 720x480 のフレームから読み取った文字が、起動、BASIC09、`mfree` の画面になる。端末は無作為に作った ANSI の列に対して pyte と同じ画面になる（映像は TMDS のシンボルから復号。`make testterm`）。
- 6809：SD カードなしで、PC 上のディスクから NitrOS-9 Level 1。起動、ファイルの書き込み、壊れたフレーム、PC 側プログラムの強制終了と再開、同時の ICE コマンド。`serial_disk.v` 単体での、壊れる回線を通した無作為な読み書き（`make testdisk`）。
- ICE：rs6809 の `--fpga tcp:...` をシミュレーションにつなぎ、コンソール、停止、ステップ、ハードウェアのブレークポイント、NitrOS-9 のプロセス表（`tests/ice_test.py`）。

Gowin EDA 1.9.11.03 Education での 6809 の機械：ロジック 9,080（44%）、レジスタ 2,550（17%）、BSRAM 46 個中 20 個。32.4MHz のクロックに対し 36.8MHz、27MHz のピクセルクロックに対し 117MHz。違反として 4 か所（0.6ns）が報告されるが、起動時に 1 回だけ起きる HDMI シリアライザのリセット解除の経路である。cpu09p のレジスタは多くても 2 クロックに 1 回しか変わらず、`m6809/tn20k_6809.sdc` にそう書いてある。

HDMI コンソールとシリアルのディスクを入れる前に、6809 の機械を GW2AR-18C にオープンソースのツールで配置配線した結果（`make check6809`。Yosys と nextpnr-himbaechel）：LUT4 8,151（39%）、FF 1,976（12%）、BSRAM 46 個中 7 個、32.4MHz のクロックに対し最大 39.6MHz。68000 の機械のこの確認には sv2v が要る（Yosys は fx68k を読めない）。MiSTeryNano はこの FPGA で Atari ST 一式と一緒に fx68k を 32MHz で動かしている。

Tang Nano 20K の実機（2026 年 12 月 24 日。6809 のビットストリームを SRAM に書き、SD カードなし、ディスクは Windows の PC 上）：

- USB シリアル経由で NitrOS-9 Level 2 が起動し、`mfree` は 952k。`tn20k` の起動からこの表示まで、921600 ボーで 3.0 秒、115200 ボーで 5.7 秒。先読み（1 回の要求で 4 セクタ、直近の 32 セクタをボードに保持）により、`dir` は 0.49 秒から 0.24 秒に、`cc1 hello.c` は 27 秒から 16 秒になった。ボードの USB チップは約 16ms ごとにしかデータを PC に渡さないので、要求の回数が効く。
- 2 台目のディスク（`--disk2`）：NitrOS-9 Level 2 の `/d1` と、FUZIX の `/dev/hda2`（ゲーム）。書いたファイルはリセット後も残っていた。FUZIX の `reboot` と、終了処理をせずに止めた後の点検も動いた。上流のままの FUZIX のカーネルは、ディスクを読み続けると 1 分以内に暴走した（3 回中 3 回）。MMU への書き込みとその控えの間にタイマー割り込みが入るため。パッチを当てると 9 分間動き続けた。
- NitrOS-9 Level 1 で、`echo` で書いたファイルと `basic09`（23KB）の複製がリセット後も正しく残る（複製は全バイト一致）。
- HDMI にコンソールがアンバーで出る。

- Windows の `tn20k --write-flash`：ビットストリームのフラッシュへの書き込みと読み戻しでの照合が 37 秒。そのあと FPGA がフラッシュから起動し、NitrOS-9 Level 2 が動いた。

実機で未確認：SD カード、ICE、保存したフラッシュの書き戻し、68000 の機械。

## ビルドせずに使う（Windows）

**[マニュアル](manual.md)** に、最初の接続から、FUZIX と NitrOS-9 を 2 台目のディスク付きで使うところまでを書いてある。要点は次のとおり。

[リリース](https://github.com/jl1nie/rs6809-fpga/releases)に、6809 の機械のビットストリームと PC 側のプログラムがある。Gowin EDA もほかのツールも要らない：

1. ボードを USB でつなぐ。ネットにつながっていれば、FTDI のドライバは Windows が自動で入れる。ボードが見つからないときは [FTDI](https://ftdichip.com/drivers/) から入れる。
2. `tn20k-gui` の「Board flash…」で、ボードのフラッシュの今の内容を保存し、ビットストリームを書き込む。以後、ボードは電源を入れると 6809 の機械として起動する。保存したファイルをビットストリームとして選べば、元の内容に戻せる。
3. ディスクイメージを追加して「Boot」を押す。リリースには、[ku](https://github.com/jl1nie/turboku) コンパイラとエディタ TurboKu を入れた FUZIX がある（`fuzix6809-system.img`。ゲームは 2 台目のディスク）。

コマンドなら `tn20k --save-flash before.bin`、続けて `tn20k --write-flash rs6809fpga_6809.fs`。macOS（Apple Silicon）と Linux 用のプログラムもリリースにある（ビットストリームは別ファイル）。フラッシュへの書き込みには [openFPGALoader](https://github.com/trabucayre/openFPGALoader) を使う。この 2 つはボードでは未確認。

### ディスクイメージ

6809 の機械用の FUZIX は、ソースと一緒にリリースに入れてある。`sh fuzix6809/build.sh 出力先` で上流のソースから作れる（docker を使い、約 1 分）。FUZIX の Multicomp09 版に、パッチ `fuzix6809/multicomp09.patch` を 1 つ当てたもの。ku と TurboKu は、`tools/make-release.sh` が [turboku](https://github.com/jl1nie/turboku) の `demo/disk.sh` でこのディスクに入れる。

NitrOS-9 にはライセンスの明記がないので、リリースには入れていない。BASIC09 入りの Level 1 のディスクは [NitrOS-9 のキット](https://raw.githubusercontent.com/kyo-ta04/nitros9-basic09-starter-kit/bf60370cfa180636cde3ee305d089d94872de82a/nitros9-runtime/NOS9_mc09_basic09.dsk)にある。Level 2 のディスクは rs6809 で `python3 scripts/build-level2-disk.py --tools` を実行して作る。

## ビルド

必要なもの：Gowin EDA（Education 版で可、`gw_sh`）、Python 3、68000 の ROM 用に m68k の binutils（`apt install binutils-m68k-linux-gnu`）。シミュレーションには Verilator 5、GHDL 4、C++ コンパイラ。

```sh
# 6809：ブート ROM はキットの 6809M.bin、中身は CamelForth（rs6809 の setup.sh が取得する）
make rom6809 ROM=../rs6809/artifacts/nitros9/6809M.bin
gw_sh m6809/build.tcl          # impl/pnr/rs6809fpga_6809.fs

# 68000
make rom68k
gw_sh m68k/build.tcl           # impl/pnr/rs6809fpga_68k.fs

openFPGALoader -b tangnano20k impl/pnr/rs6809fpga_6809.fs        # SRAM へ（-f でフラッシュ）
```

Windows の Gowin `programmer_cli` では、ボードの USB のうち JTAG 側を指定する。`--scan-cables` に 2 つの location が出て、UART 側を選ぶとツールが止まったままになる（手元では 433 が JTAG、434 が UART）：

```sh
programmer_cli --device GW2AR-18C --cable-index 4 --location 433 --operation_index 0                      # ID 0x0000081B が出ること
programmer_cli --device GW2AR-18C --cable-index 4 --location 433 --operation_index 2 --fsFile FILE.fs     # SRAM
```

`make check6809`／`make check68k` はオープンソースのツール（Yosys、nextpnr-himbaechel）で合成と配置配線をして、Gowin EDA なしで資源とタイミングを見る。

## SD カード

6809：NitrOS-9 のイメージを LBA 0 から書く（rs6809 と同じイメージ。Level 1 はキットのもの、Level 2 は rs6809 で `python3 scripts/build-level2-disk.py --tools` で作ったもの）。

```sh
sudo dd if=../rs6809/artifacts/nitros9/multicomp09_sd.img of=/dev/sdX bs=1M conv=fsync     # Level 1
sudo dd if=../rs6809/artifacts/level2-tools/multicomp09-level2-tools.img of=/dev/sdX bs=1M conv=fsync  # Level 2
```

どちらも同じ ROM から起動する（CamelForth で `NITROS9`）。

68000：カードは 512MB ずつ 4 スロット。ブート ROM がスロットを聞く（2 秒で既定の 0）。`tools/mksd68k.py` でイメージを作る。

```sh
# rs6809 側：8MB 用の FUZIX カーネルと、TPA が $800000 で終わる CP/M の BIOS
sh scripts/build-fuzix-tiny68k.sh --tn20k        # artifacts/fuzix68k-tn20k/disk.img（./setup.sh ならリリースから取得）
python3 scripts/build-cpm68k-bios.py --tn20k     # examples/cpm68k/bios-tn20k.sr
# こちら側
python3 tools/mksd68k.py sd68k.img \
  0=fuzix:../rs6809/artifacts/fuzix68k-tn20k/disk.img \
  1=cpm:../rs6809/artifacts/cpm68k/a.img:../rs6809/artifacts/cpm68k/dist/DISK8/CPM15000.SR,../rs6809/examples/cpm68k/bios-tn20k.sr
sudo dd if=sd68k.img of=/dev/sdX bs=1M conv=sparse,fsync
```

書き込みはカードに残る。書き戻せるようにイメージを残しておく。

## 使い方

### SD カードなしで NitrOS-9 を動かす（6809）

`host/` は PC 用のプログラム（Rust。Windows と Linux）で、ボードの USB シリアル 1 本でコンソール、ディスク、ICE の中継を兼ねる：

```sh
cd host && cargo build --release
./target/release/tn20k --disk ../../rs6809/artifacts/level2-tools/multicomp09-level2-tools.img
```

ボードを探してリセットし、CamelForth のプロンプトで `NITROS9` を打ち（S2 のあとも同じ）、イメージを SD カードの代わりに見せる。既定は 921600 ボー。ゲストからは同じ SD 制御に見えるので、ROM もドライバもイメージもそのまま使える。書き込みはイメージに残る（`--discard` なら残さない）。壊れた転送や欠けた転送はやり直す。プログラムが止まると、機械は次のディスクアクセスで待ち、再び起動すると続く（`--no-reset`）。S1 で SD カードと 115200 ボーに戻る。ICE はこのプログラムにつなぐ：`rs6809 --fpga tcp:127.0.0.1:6820 --ice`。プロトコルは `common/serial_disk.v` に書いてある。この `tn20k` は古いビットストリームのボードにも使えるが、古い `tn20k` は新しいビットストリームには使えない。

ディスクは、rs6809 で `python3 scripts/build-level2-disk.py --tools` を実行して作る Level 2 のものを使う。BASIC09、Microware C、行エディタの `edit`、`dir`、`list`、`copy`、`makdir`、`free` などが入っている（`basic09`、`cc1`、`edit` と、これらの大半は実機で確認）。起動時に日時を聞かれるが、`tn20k` が PC の時計で答える（`--no-clock` で答えない）。`--tools` を付けないディスクのコマンドはごく少ない。`edit` の例（行の先頭に空白を置くと、その行を追加する）：

```text
OS9:edit /dd/memo
E: first line
E:^
E:l*
E:c/first/FIRST/
E:q
```

### ウィンドウ版：`tn20k-gui`

`tn20k` と同じことをウィンドウで行う（Windows と Linux、表示は英語。`make gui`、または `host/` で `cargo build --release --features gui`）：

![tn20k-gui](../tn20k-gui.png)

- **Images**：NitrOS-9 と FUZIX のイメージの一覧。選んで起動し、コピーを作り、2 台目のディスクを付け（`--disk2`）、NitrOS-9 用の空のディスクも作れる（`--new-disk`）。カードのイメージ（`.img`）と、OS-9 のディスクそのもの（`.dsk`、256 バイトのセクタ）の両方が使える（`tn20k --disk` でも同じ）。「Keep what the OS writes」を外すと、変更は停止時に消える。
- **Screen**：コンソール。HDMI と同じフォントで描く。起動時の日時の質問には PC の時計で答える。
- **Files**：NitrOS-9 のイメージの中を見て、PC とファイルをやり取りし、フォルダの作成と削除ができる。テキストの改行は変換する（OS-9 は CR）。使用中のイメージは変更できないので、先に Stop で停止する。変更はファイルに直接書かれるので、コピーを使うこと。

キーはそのまま NitrOS-9 に届く。Ctrl-E でプログラムが止まる（Ctrl-C もだが、BASIC09 は無視する）。端末の設定でフロー制御がオフなので、Ctrl-S と Ctrl-Q では表示は止まらない。

### デモ：BASIC09 でマンデルブロ集合

NitrOS-9 の BASIC09 で、マンデルブロ集合を文字で描く。PC の端末と、HDMI のアンバーの画面の両方に出る。起動、BASIC09 の開始、プログラムの打ち込み、実行まで `tn20k` に任せられる。実機で約 36 秒：

```sh
tn20k --disk multicomp09-level2-tools.img --discard --script examples/mandelbrot.tsv --until Ready
```

`--discard` を付けるとディスクイメージは変わらない。自分で打つときは `--script` を付けずに `tn20k --disk multicomp09-level2-tools.img` で起動し、`OS9:` が出たら次のように入力する（BASIC09 のプロンプトは `B:`、エディタは `E:`）：

```text
OS9:basic09
B:e mandel
10 DIM X,Y,I:INTEGER
20 DIM A,B,T,CA,CB:REAL
30 FOR Y=-11 TO 11
40 FOR X=-39 TO 39
50 CA=X*.0458
60 CB=Y*.0909
70 A=CA
80 B=CB
90 FOR I=0 TO 15
100 T=A*A-B*B+CA
110 B=2.*A*B+CB
120 A=T
130 IF A*A+B*B>4. THEN 180
140 NEXT I
150 PRINT " ";
160 GOTO 210
180 IF I<=9 THEN 200
190 I=I+7
200 PRINT CHR$(48+I);
210 NEXT X
220 PRINT
230 NEXT Y
240 END
q
B:run mandel
```

実機が描いた図：

```text
000000011111111111111111122222233347E7AA322222111100000000000000000000000000000
000001111111111111111122222222333568DF85433222211111100000000000000000000000000
0001111111111111111122222223334469      643333222111110000000000000000000000000
0111111111111111122222223344455679     C765444432211111100000000000000000000000
11111111111111122222333345C D9B          E 8778D5321111110000000000000000000000
111111111111222333333344569                    95332111111000000000000000000000
111111112224444333344456                       75432211111100000000000000000000
11222222334886569865566A                        E832211111110000000000000000000
2222233334568D F    D99D                        8532221111111000000000000000000
22233333466CF         E                         8432221111111000000000000000000
234444568 FE                                    5432221111111000000000000000000
                                              864332221111111000000000000000000
234444568 FE                                    5432221111111000000000000000000
22233333466CF         E                         8432221111111000000000000000000
2222233334568D F    D99D                        8532221111111000000000000000000
11222222334886569865566A                        E832211111110000000000000000000
111111112224444333344456                       75432211111100000000000000000000
111111111111222333333344569                    95332111111000000000000000000000
11111111111111122222333345C D9B          E 8778D5321111110000000000000000000000
0111111111111111122222223344455679     C765444432211111100000000000000000000000
0001111111111111111122222223334469      643333222111110000000000000000000000000
000001111111111111111122222222333568DF85433222211111100000000000000000000000000
000000011111111111111111122222233347E7AA322222111100000000000000000000000000000
```

数字（0〜9、続いて A〜F）は点が発散するまでの回数で、16 回で発散しなかった点は空白。図は 79 x 23 文字で、次のプロンプトと合わせて 80x25 の画面に収まる。別の場所を見るには、50 行と 60 行の係数を変えるか、`CA=X*.02-.75` のようにずらす。

プログラムを残すには、イメージのコピーを使い、`--discard` を付けずに起動する。BASIC09 の `save` でディスクに書き、リセット後は `load` で読み戻す（`bye` で BASIC09 を終わる）：

```text
B:save mandel
B:bye
OS9:basic09
B:load mandel
B:run mandel
```

### 端末、ボタン、LED

コンソールは Tang Nano 20K の USB シリアル（BL616 の 2 つ目のインターフェース。Linux では `/dev/ttyUSB1`）、115200 8N1。端末ソフトでそのまま使える。違いは 1 点だけで、同じポートにデバッガも載るので 0x10（Ctrl-P）は 2 回送り、2 回出る。

### HDMI コンソール（6809）

コンソールの出力は HDMI にも出る：アンバーの 80 桁 25 行、720x480 60Hz（DVI 信号、音声なし）。端末を回路で作ってあるので（`common/term80x25.v`）、NitrOS-9 側のドライバは要らず、USB シリアルと ICE も従来どおり使える。キー入力はこれまでどおりシリアルから：PC の端末ソフトで打つ。

- FF は画面消去（BASIC09 など OS-9 のプログラムの使い方）。VT100/ANSI：カーソルの移動と位置指定、消去、行と文字の挿入・削除、スクロール領域、保存と復元、太字（明るい色）、下線、反転。色は無視し、状態の問い合わせには答えない。
- 128〜255 はコードページ 437。フォントは Spleen 8x16。別の 8x16 の BDF フォントは `tools/mkfont.py` で変換できる。

S2 で機械をリセット（RAM とカードの中身は残る）。

### 実 CPU での ICE

rs6809 の ICE（ブラウザ UI と VS Code/DAP）がエミュレータの代わりに FPGA の CPU を使う：

```sh
cd ../rs6809
./target/release/rs6809 --fpga /dev/ttyUSB1 --ice                       # 6809、NitrOS-9 モニタ
./target/release/rs6809 --cpu 68000 --fpga /dev/ttyUSB1 --os fuzix \
    --symbols artifacts/fuzix68k-tn20k/fuzix.sym --ice                    # 68000、FUZIX モニタ
# http://127.0.0.1:6809/ 。--dap で VS Code もいつも通り
```

- 停止と停止の間、CPU は FPGA 上で全速で走る。ブレークポイント（8 個）とウォッチポイント（4 個、アドレス範囲、読み／書き）はハードウェア。条件、ヒット回数、ログポイントはハードウェアが止まったときに ICE が評価する。
- 停止、ステップ、ステップオーバー（戻り番地にブレークポイント）、レジスタとメモリ（読み書き）、逆アセンブル、シンボル、C の変数、OS の表示（プロセス、モジュール、メモリ）はエミュレータと同じに使える。
- ソース行のステップ、ステップアウト、システムコールでの停止とシステムコールの記録は 1 命令ずつ見る必要があり、その間 ICE はハードウェアを 1 命令ずつステップさせる（遅い。115200 ボーで毎秒数百命令）。
- 実機ではできないこと：逆実行（記録）、状態の保存と読み込み、サイクル数（代わりに時間を出す）。リセットは ROM から機械を起こし直し、最初の命令で止まる。
- ステップ中は割り込みを止める。CPU が止まっている間、6809 のタイマーと DUART のカウンタ／タイマーも止まる。

しくみ：6809 の cpu09p にはレジスタ、次の命令の番地でのブレーク、レジスタ書き込みのポートを足した（tools/patch-cpu09p.py）。止まっている間はデバッグ回路が機械のバスでメモリを読み書きする。fx68k は改造しない：レベル 7 割り込み（停止、ウォッチポイント）、ブレークポイントの命令の代わりに見せる ILLEGAL、ステップ後のトレース例外で、使っている間だけ現れるデバッグ窓のスタブモニタ（`m68k/rom/stub.S`）に CPU を入れ、スタブがメールボックスにレジスタを置き、ホストがそこを読み書きする。

### シミュレーション

```sh
make rom6809 && make sim
cd sim/build
./sim_mc09 -s ../../../rs6809/artifacts/nitros9/multicomp09_sd.img              # コンソールはこの端末
./sim_mc09 -s IMAGE -S ../../tests/nitros9-basic09.tsv -u "42"                  # スクリプトで 42 まで
./sim_t68k -s sd68k.img -S ../../tests/fuzix-boot.tsv -u "Welcome to FUZIX"
./sim_t68k -s sd68k.img -S ../../tests/fuzix-boot.tsv -B ../../tests/fuzix-tty2.tsv -V "tty2 "   # チャンネル B：-B でスクリプト、-V で停止、-T ポートで telnet
./sim_mc09 -s IMAGE -t 6820 &    # シリアルを TCP に：rs6809 --fpga tcp:127.0.0.1:6820 --ice
```

### 実機での最初の確認

1. カードなしで 6809 のビットストリームを書き、`tn20k` をディスクイメージ付きで起動するか端末ソフトをつなぎ、USB シリアルと HDMI に CamelForth の表示が出ること（出なければピンと BL616 のファームウェア）。
2. NitrOS-9 のカードを入れて `NITROS9`。読めない、データがおかしいときは、まず SDRAM の読み込みタイミング（`common/sdram.v` の `S_WAIT` の phase 2）。
3. ICE をつなぐ：`rs6809 --fpga /dev/ttyUSB1 --ice`。

## ライセンス

コンソールのフォント（`common/font8x16.hex`）は Spleen で、BSD-2-Clause（`common/LICENSE.spleen`）。

GPL-3.0（[LICENSE](../../LICENSE)）。CPU コア（cpu09p、fx68k）と MiSTeryNano の SD 制御（`sd_rw.v`、`sdcmd_ctrl.v`）が GPL-3.0 で、`sim/sdcard.h` の SD カードモデルは MiSTeryNano のものを元にした。Grant Searle の Multicomp と Neal Crook の mem_mapper2 は GPL と両立しないので使わず、Multicomp の装置は rs6809 の仕様から書いた。rs6809 本体は MIT のまま。
