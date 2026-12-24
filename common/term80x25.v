// term80x25.v - an 80x25 text terminal on a 720x480p60 picture: the console
// output goes in as bytes, amber characters come out as pixels.
//
// 720 pixels are 80 cells of 9x16 (the ninth column is blank, except that
// the line-drawing characters $C0-$DF repeat the eighth); the 400 lines of
// text are centred in the 480.
//
// Control codes: BS, TAB, LF, VT, CR, and FF, which clears the screen (as on
// OS-9 terminals). VT100/ANSI sequences: ESC 7 8 D E M c, CSI A B C D E F G
// H J K L M P S T X @ d f m r s u, ?7 h/l (wrap), ?25 h/l (cursor). SGR: bold
// (bright amber), underline, reverse; colours are ignored. Nothing is ever
// sent back (no answer to status requests): the host has only one input,
// and it belongs to the keyboard.
//
// The rows of the screen are found through a table (map), so scrolling a
// region moves table entries, not characters.
// GPL-3.0-or-later.
module term80x25 #(parameter FONT_HEX = "font8x16.hex") (
    input             clk,
    input             rst_n,
    input             in_valid,        // one byte, only while in_ready
    input      [7:0]  in_data,
    output            in_ready,

    input             pclk,            // 27 MHz
    input             prst_n,
    output reg [23:0] rgb,
    output reg        hsync,           // low during the pulse
    output reg        vsync,
    output reg        de
);
localparam [4:0] LAST_ROW = 5'd24;
localparam [6:0] LAST_COL = 7'd79;

// ---------------- the screen ----------------
// {underline, bold, reverse, character}, 2000 cells
reg  [10:0] cells [0:2047];
reg         a_we;
reg  [10:0] a_addr, a_din, a_q;
always @(posedge clk) begin
    if (a_we) cells[a_addr] <= a_din;
    else a_q <= cells[a_addr];
end
function [10:0] cell_addr;             // row * 80 + column
    input [4:0] r;
    input [6:0] c;
    cell_addr = {r, 6'd0} + {2'd0, r, 4'd0} + {4'd0, c};
endfunction
localparam [10:0] BLANK = 11'h020;

reg [4:0] map [0:24];                  // screen row -> row in cells

// ---------------- the terminal ----------------
reg [4:0] row, s_row, rtop, rbot;      // cursor, saved cursor, scroll region
reg [6:0] col, s_col;
reg       wrap, s_wrap;                // column 80 is written: wrap at the next one
reg [2:0] attr, s_attr;                // {underline, bold, reverse}
reg       autowrap, cur_on;

// (fsm_encoding: Yosys 0.72 crashes when it extracts these two)
localparam P_GND = 3'd0, P_ESC = 3'd1, P_SKIP = 3'd2, P_CSI = 3'd3, P_STR = 3'd4, P_STRE = 3'd5;
(* fsm_encoding = "none" *) reg [2:0] ps;
reg       priv, bad;
reg [7:0] par [0:15];
reg [3:0] npar;
reg       pfull;                        // more than 16 parameters: the rest is dropped

localparam E_IDLE = 4'd0, E_FILL = 4'd1, E_SCROLL = 4'd2, E_SGR = 4'd3, E_CP0 = 4'd4,
           E_CP1 = 4'd5, E_CP2 = 4'd6, E_CSI = 4'd7;
(* fsm_encoding = "none" *) reg [3:0] es;
reg [4:0] f_row, f_erow;               // fill from (f_row, f_col) to (f_erow, f_ecol)
reg [6:0] f_col, f_ecol;
reg       sc_down;                     // scroll rows sc_top..rbot, sc_n times
reg [4:0] sc_top, sc_bot, sc_n;
reg [3:0] sgr_i;
reg [2:0] sgr_skip;
reg [6:0] cp_src, cp_dst;              // moving characters inside a line
reg       cp_ins;
reg [6:0] cp_n;
reg       sc_run;
reg [4:0] sc_left;
reg       again;                       // a byte held while its new line is made
reg [7:0] held;
reg [7:0] fin;                         // the final character of a CSI sequence
assign in_ready = (es == E_IDLE) && !in_valid && !again;

wire [7:0] n1 = (par[0] == 8'd0) ? 8'd1 : par[0];      // a count: 0 means 1
wire [7:0] n2 = (par[1] == 8'd0) ? 8'd1 : par[1];
wire [4:0] n1r = (n1 > 8'd25) ? 5'd25 : n1[4:0];
wire [6:0] left = 7'd80 - col;                         // cells from the cursor on
wire [6:0] n1c = (n1 > {1'b0, left}) ? left : n1[6:0];
// the limits of cursor up/down: the scroll region, when the cursor is in it
wire [4:0] lim_up = (row >= rtop) ? rtop : 5'd0;
wire [4:0] lim_dn = (row <= rbot) ? rbot : LAST_ROW;
wire [4:0] room_up = row - lim_up;
wire [4:0] room_dn = lim_dn - row;
wire [4:0] up_row = (n1 > {3'd0, room_up}) ? lim_up : row - n1[4:0];
wire [4:0] dn_row = (n1 > {3'd0, room_dn}) ? lim_dn : row + n1[4:0];
wire [6:0] abs_col = (n1 > 8'd80) ? LAST_COL : n1[6:0] - 7'd1;
wire [4:0] abs_row = (n1 > 8'd25) ? LAST_ROW : n1[4:0] - 5'd1;
wire [6:0] abs_col2 = (n2 > 8'd80) ? LAST_COL : n2[6:0] - 7'd1;
wire [4:0] bot_par = (par[1] == 8'd0 || par[1] > 8'd25) ? LAST_ROW : par[1][4:0] - 5'd1;

integer i;

task fill(input [4:0] r0, input [6:0] c0, input [4:0] r1, input [6:0] c1);
    begin f_row <= r0; f_col <= c0; f_erow <= r1; f_ecol <= c1; es <= E_FILL; end
endtask
task scroll(input down, input [4:0] t, input [4:0] b, input [4:0] n);
    begin sc_down <= down; sc_top <= t; sc_bot <= b; sc_n <= n; es <= E_SCROLL; end
endtask
task put(input [7:0] ch);
    begin
        a_we <= 1'b1; a_din <= {attr, ch}; a_addr <= cell_addr(map[row], col);
        if (col == LAST_COL) wrap <= 1'b1; else col <= col + 7'd1;
    end
endtask
task line_feed;
    begin
        if (row == rbot) scroll(1'b0, rtop, rbot, 5'd1);
        else if (row != LAST_ROW) row <= row + 5'd1;
    end
endtask
task soft_reset;
    begin
        row <= 5'd0; col <= 7'd0; wrap <= 1'b0; attr <= 3'd0;
        s_row <= 5'd0; s_col <= 7'd0; s_wrap <= 1'b0; s_attr <= 3'd0;
        rtop <= 5'd0; rbot <= LAST_ROW; autowrap <= 1'b1; cur_on <= 1'b1;
        ps <= P_GND;
        fill(5'd0, 7'd0, LAST_ROW, LAST_COL);
    end
endtask

always @(posedge clk or negedge rst_n) begin
    if (!rst_n) begin
        for (i = 0; i < 25; i = i + 1) map[i] <= i;
        for (i = 0; i < 16; i = i + 1) par[i] <= 8'd0;
        a_we <= 1'b0; a_addr <= 11'd0; a_din <= BLANK;
        priv <= 1'b0; bad <= 1'b0; npar <= 4'd0; fin <= 8'd0;
        sc_down <= 1'b0; sc_top <= 5'd0; sc_bot <= 5'd0; sc_n <= 5'd0;
        sc_run <= 1'b0; sc_left <= 5'd0; again <= 1'b0; held <= 8'd0; pfull <= 1'b0;
        sgr_i <= 4'd0; sgr_skip <= 3'd0;
        cp_src <= 7'd0; cp_dst <= 7'd0; cp_ins <= 1'b0; cp_n <= 7'd0;
        soft_reset;
    end else begin
        a_we <= 1'b0;
        case (es)
        E_IDLE: if (in_valid) begin
            if (ps == P_STR) begin                     // OSC, DCS...: skip to BEL or ESC backslash
                if (in_data == 8'h07) ps <= P_GND;
                else if (in_data == 8'h1b) ps <= P_STRE;
            end else if (ps == P_STRE) ps <= P_GND;
            else if (in_data < 8'h20) case (in_data)
                8'h08: begin if (col != 7'd0) col <= col - 7'd1; wrap <= 1'b0; end
                8'h09: begin col <= (col >= 7'd72) ? LAST_COL : {col[6:3] + 4'd1, 3'd0}; wrap <= 1'b0; end
                8'h0a, 8'h0b: begin wrap <= 1'b0; line_feed; end
                8'h0c: begin row <= 5'd0; col <= 7'd0; wrap <= 1'b0; fill(5'd0, 7'd0, LAST_ROW, LAST_COL); end
                8'h0d: begin col <= 7'd0; wrap <= 1'b0; end
                8'h18, 8'h1a: ps <= P_GND;
                8'h1b: ps <= P_ESC;
                default: ;
                endcase
            else case (ps)
            P_GND: if (in_data != 8'h7f) begin
                if (wrap && autowrap) begin
                    // first the new line; the same byte is taken again after it
                    wrap <= 1'b0; col <= 7'd0; line_feed; again <= 1'b1; held <= in_data;
                end else put(in_data);
            end
            P_ESC: begin
                ps <= P_GND;
                case (in_data)
                "[": begin
                    ps <= P_CSI; priv <= 1'b0; bad <= 1'b0; npar <= 4'd0; pfull <= 1'b0;
                    for (i = 0; i < 16; i = i + 1) par[i] <= 8'd0;
                end
                "]", "P", "X", "^", "_": ps <= P_STR;
                "(", ")", "*", "+", "#", "%", " ": ps <= P_SKIP;
                "7": begin s_row <= row; s_col <= col; s_wrap <= wrap; s_attr <= attr; end
                "8": begin row <= s_row; col <= s_col; wrap <= s_wrap; attr <= s_attr; end
                "D": begin wrap <= 1'b0; line_feed; end
                "E": begin wrap <= 1'b0; col <= 7'd0; line_feed; end
                "M": begin
                    wrap <= 1'b0;
                    if (row == rtop) scroll(1'b1, rtop, rbot, 5'd1);
                    else if (row != 5'd0) row <= row - 5'd1;
                end
                "c": soft_reset;
                default: ;
                endcase
            end
            P_SKIP: ps <= P_GND;
            P_CSI: begin
                if (in_data >= "0" && in_data <= "9") begin
                    // saturates: 255 is beyond every limit here
                    if (pfull) ;
                    else if (par[npar] > 8'd24) par[npar] <= 8'd255;
                    else par[npar] <= par[npar] * 8'd10 + {4'd0, in_data[3:0]};
                end else if (in_data == ";" || in_data == ":") begin
                    if (npar != 4'd15) npar <= npar + 4'd1; else pfull <= 1'b1;
                end else if (in_data == "?") priv <= 1'b1;
                else if (in_data < 8'h40) bad <= 1'b1;  // >, =, !, space...: not ours
                else begin
                    ps <= P_GND;
                    if (!bad) begin fin <= in_data; es <= E_CSI; end
                end
            end
            default: ps <= P_GND;
            endcase
        end else if (again) begin
            again <= 1'b0;
            put(held);
        end

        E_CSI: begin
            es <= E_IDLE;
            if (priv) begin
                if (fin == "h" || fin == "l") for (i = 0; i < 16; i = i + 1) if (i <= npar) begin
                    if (par[i] == 8'd7) autowrap <= (fin == "h");
                    if (par[i] == 8'd25) cur_on <= (fin == "h");
                end
            end else case (fin)
            "A": begin row <= up_row; wrap <= 1'b0; end
            "B", "e": begin row <= dn_row; wrap <= 1'b0; end
            "C", "a": begin col <= (n1 >= {1'b0, left}) ? LAST_COL : col + n1[6:0]; wrap <= 1'b0; end
            "D": begin col <= (n1 >= {1'b0, col}) ? 7'd0 : col - n1[6:0]; wrap <= 1'b0; end
            "E": begin row <= dn_row; col <= 7'd0; wrap <= 1'b0; end
            "F": begin row <= up_row; col <= 7'd0; wrap <= 1'b0; end
            "G", "`": begin col <= abs_col; wrap <= 1'b0; end
            "d": begin row <= abs_row; wrap <= 1'b0; end
            "H", "f": begin row <= abs_row; col <= abs_col2; wrap <= 1'b0; end
            "J": begin wrap <= 1'b0; case (par[0])
                8'd0: fill(row, col, LAST_ROW, LAST_COL);
                8'd1: fill(5'd0, 7'd0, row, col);
                8'd2, 8'd3: fill(5'd0, 7'd0, LAST_ROW, LAST_COL);
                default: ;
                endcase end
            "K": begin wrap <= 1'b0; case (par[0])
                8'd0: fill(row, col, row, LAST_COL);
                8'd1: fill(row, 7'd0, row, col);
                8'd2: fill(row, 7'd0, row, LAST_COL);
                default: ;
                endcase end
            "X": begin wrap <= 1'b0; fill(row, col, row, col + n1c - 7'd1); end
            "L": if (row >= rtop && row <= rbot) begin col <= 7'd0; wrap <= 1'b0; scroll(1'b1, row, rbot, n1r); end
            "M": if (row >= rtop && row <= rbot) begin col <= 7'd0; wrap <= 1'b0; scroll(1'b0, row, rbot, n1r); end
            "S": scroll(1'b0, rtop, rbot, n1r);
            "T": scroll(1'b1, rtop, rbot, n1r);
            "@": begin                                  // open a gap: from the right
                cp_ins <= 1'b1; cp_n <= n1c; wrap <= 1'b0;
                cp_dst <= LAST_COL; cp_src <= LAST_COL - n1c;
                if (n1c == left) fill(row, col, row, LAST_COL); else es <= E_CP0;
            end
            "P": begin                                  // close a gap: from the left
                cp_ins <= 1'b0; cp_n <= n1c; wrap <= 1'b0;
                cp_dst <= col; cp_src <= col + n1c;
                if (n1c == left) fill(row, col, row, LAST_COL); else es <= E_CP0;
            end
            "m": begin sgr_i <= 4'd0; sgr_skip <= 3'd0; es <= E_SGR; end
            "r": if (abs_row < bot_par) begin
                rtop <= abs_row; rbot <= bot_par; row <= 5'd0; col <= 7'd0; wrap <= 1'b0;
            end
            "s": begin s_row <= row; s_col <= col; s_wrap <= wrap; s_attr <= attr; end
            "u": begin row <= s_row; col <= s_col; wrap <= s_wrap; attr <= s_attr; end
            default: ;
            endcase
        end

        E_FILL: begin
            a_we <= 1'b1; a_din <= BLANK; a_addr <= cell_addr(map[f_row], f_col);
            if (f_row == f_erow && f_col == f_ecol) es <= E_IDLE;
            else if (f_col == LAST_COL) begin f_col <= 7'd0; f_row <= f_row + 5'd1; end
            else f_col <= f_col + 7'd1;
        end

        E_SCROLL: begin
            // one row per clock; the rows that come in are then blanked
            if (sc_n > sc_bot - sc_top + 5'd1) sc_n <= sc_bot - sc_top + 5'd1;
            else if (!sc_run) begin sc_run <= 1'b1; sc_left <= sc_n; end
            else if (sc_left != 5'd0) begin
                sc_left <= sc_left - 5'd1;
                for (i = 0; i < 25; i = i + 1) if (i >= sc_top && i <= sc_bot) begin
                    if (sc_down) map[i] <= (i == sc_top) ? map[sc_bot] : map[(i == 0) ? 0 : i - 1];
                    else map[i] <= (i == sc_bot) ? map[sc_top] : map[(i == 24) ? 24 : i + 1];
                end
            end else begin
                sc_run <= 1'b0;
                if (sc_down) fill(sc_top, 7'd0, sc_top + sc_n - 5'd1, LAST_COL);
                else fill(sc_bot - sc_n + 5'd1, 7'd0, sc_bot, LAST_COL);
            end
        end

        E_SGR: begin
            if (sgr_skip != 3'd0) sgr_skip <= sgr_skip - 3'd1;
            else case (par[sgr_i])
            8'd0: attr <= 3'd0;
            8'd1: attr[1] <= 1'b1;
            8'd4: attr[2] <= 1'b1;
            8'd7: attr[0] <= 1'b1;
            8'd22: attr[1] <= 1'b0;
            8'd24: attr[2] <= 1'b0;
            8'd27: attr[0] <= 1'b0;
            // 256 and true colours: their numbers are not attributes
            8'd38, 8'd48: sgr_skip <= (par[sgr_i + 4'd1] == 8'd5) ? 3'd2 : (par[sgr_i + 4'd1] == 8'd2) ? 3'd4 : 3'd0;
            default: ;
            endcase
            sgr_i <= sgr_i + 4'd1;
            if (sgr_i == npar) es <= E_IDLE;
        end

        // move one character: address, wait for the RAM, write
        E_CP0: begin a_addr <= cell_addr(map[row], cp_src); es <= E_CP1; end
        E_CP1: es <= E_CP2;
        E_CP2: begin
            a_we <= 1'b1; a_din <= a_q; a_addr <= cell_addr(map[row], cp_dst);
            es <= E_CP0;
            if (cp_ins) begin
                cp_src <= cp_src - 7'd1; cp_dst <= cp_dst - 7'd1;
                if (cp_src == col) fill(row, col, row, col + cp_n - 7'd1);
            end else begin
                cp_src <= cp_src + 7'd1; cp_dst <= cp_dst + 7'd1;
                if (cp_src == LAST_COL) fill(row, 7'd80 - cp_n, row, LAST_COL);
            end
        end
        default: es <= E_IDLE;
        endcase
    end
end

// ---------------- what the picture shows ----------------
// Once a frame, below the text, the video side asks for a copy of the row
// table and the cursor; the copy is stable long before the next frame's
// first text line, so its bits cross to pclk without further care.
reg       v_ask;
reg [2:0] ask_s;
reg [4:0] smap [0:24];
reg [4:0] c_row;
reg [6:0] c_col;
reg       c_on;
integer j;
always @(posedge clk or negedge rst_n) begin
    if (!rst_n) begin
        ask_s <= 3'd0; c_row <= 5'd0; c_col <= 7'd0; c_on <= 1'b0;
        for (j = 0; j < 25; j = j + 1) smap[j] <= j;
    end else begin
        ask_s <= {ask_s[1:0], v_ask};
        if (ask_s[2] != ask_s[1]) begin
            c_row <= row; c_col <= col; c_on <= cur_on;
            for (j = 0; j < 25; j = j + 1) smap[j] <= map[j];
        end
    end
end

// ---------------- video ----------------
// 720x480p60 (CTA-861 VIC 2/3): 858 x 525 at 27 MHz, both syncs negative.
reg [9:0] hc, vc;
reg [6:0] v_col;                       // cell and pixel in it
reg [3:0] v_px;
reg [4:0] v_row;                       // text row and line in it
reg [3:0] v_ln;
reg [5:0] frame;
wire h_last = (hc == 10'd857);
wire v_text = (vc >= 10'd40 && vc < 10'd440);
always @(posedge pclk or negedge prst_n) begin
    if (!prst_n) begin
        hc <= 10'd0; vc <= 10'd0; v_col <= 7'd0; v_px <= 4'd0; v_row <= 5'd0; v_ln <= 4'd0;
        frame <= 6'd0; v_ask <= 1'b0;
    end else begin
        hc <= h_last ? 10'd0 : hc + 10'd1;
        if (h_last) begin
            v_px <= 4'd0; v_col <= 7'd0;
            vc <= (vc == 10'd524) ? 10'd0 : vc + 10'd1;
            if (!v_text) begin v_row <= 5'd0; v_ln <= 4'd0; end
            else begin
                v_ln <= v_ln + 4'd1;
                if (v_ln == 4'd15) v_row <= v_row + 5'd1;
            end
            if (vc == 10'd440) begin v_ask <= !v_ask; frame <= frame + 6'd1; end
        end else if (v_px == 4'd8) begin v_px <= 4'd0; v_col <= v_col + 7'd1; end
        else v_px <= v_px + 4'd1;
    end
end

reg [7:0] font [0:4095];
initial $readmemh(FONT_HEX, font);
wire [4:0] v_phys = smap[(v_row > LAST_ROW) ? LAST_ROW : v_row];

// 1: cell address  2: cell  3: font row  4: shift register  5: colour
reg [10:0] b_addr, b_q;
reg [7:0]  f_q, sh8;
reg [2:0]  at3, at4;
reg        load1, load2, load3, cu1, cu2, cu3, cu4, last;
reg [3:0]  ln1, ln2, ln3, ln4;
reg        box3;
reg [3:0]  hs_d, vs_d, de_d, tx_d;
always @(posedge pclk) b_q <= cells[b_addr];
always @(posedge pclk) f_q <= font[{b_q[7:0], ln2}];
always @(posedge pclk or negedge prst_n) begin
    if (!prst_n) begin
        b_addr <= 11'd0; sh8 <= 8'd0; at3 <= 3'd0; at4 <= 3'd0;
        load1 <= 1'b0; load2 <= 1'b0; load3 <= 1'b0; cu1 <= 1'b0; cu2 <= 1'b0; cu3 <= 1'b0; cu4 <= 1'b0;
        last <= 1'b0; ln1 <= 4'd0; ln2 <= 4'd0; ln3 <= 4'd0; ln4 <= 4'd0; box3 <= 1'b0;
        hs_d <= 4'hf; vs_d <= 4'hf; de_d <= 4'd0; tx_d <= 4'd0;
        rgb <= 24'd0; hsync <= 1'b1; vsync <= 1'b1; de <= 1'b0;
    end else begin
        b_addr <= cell_addr(v_phys, v_col);
        load1 <= (v_px == 4'd0); load2 <= load1; load3 <= load2;
        cu1 <= c_on && !frame[5] && v_row == c_row && v_col == c_col; cu2 <= cu1; cu3 <= cu2;
        ln1 <= v_ln; ln2 <= ln1; ln3 <= ln2;
        at3 <= b_q[10:8];
        box3 <= (b_q[7:5] == 3'b110);
        if (load3) begin
            sh8 <= f_q; last <= box3 && f_q[0]; at4 <= at3; cu4 <= cu3; ln4 <= ln3;
        end else sh8 <= {sh8[6:0], last};

        hs_d <= {hs_d[2:0], !(hc >= 10'd736 && hc < 10'd798)};
        vs_d <= {vs_d[2:0], !(vc >= 10'd489 && vc < 10'd495)};
        de_d <= {de_d[2:0], (hc < 10'd720 && vc < 10'd480)};
        tx_d <= {tx_d[2:0], (hc < 10'd720 && v_text)};
        hsync <= hs_d[3]; vsync <= vs_d[3]; de <= de_d[3];
        // the amber of a P3 phosphor; bold is brighter
        rgb <= (tx_d[3] && ((sh8[7] || (at4[2] && ln4 == 4'd14)) ^ at4[0] ^ cu4)) ?
               (at4[1] ? 24'hffe090 : 24'hffb000) : 24'h000000;
    end
end
endmodule
