// serial_disk.v - a disk on the PC at the other end of the serial port: the
// same client interface as sd_sector.v, with the sectors read from and
// written to an image by tools/tn20k.py. Shares the port with the console
// and the ICE (dbg_link.v, codes from 0x80).
//
// Every frame's data ends with a CRC-16 (CCITT, initially FFFF, high byte
// first) over the bytes before it. tag names a request; answers to an older
// one are ignored.
//   PC to board                          board to PC
//   80 flags                      ->     90 version flags div(2)
//      flags: bit 0 the disk is on the PC (else the SD card), bit 1 reset
//      the machine; div: the clocks per bit of the power-on speed
//   83 div(2)                     ->     93 div(2), then both change speed;
//      without a good frame at the new speed in time, back to the old one
//   81 tag chunk data(128)        <-     91 tag lba(4)               read
//   82 tag status                 <-     92 tag chunk lba(4) data(128)  write
// A sector is four chunks. A request without its answer is repeated for as
// long as it takes, so the PC program can be stopped and started again.
// GPL-3.0-or-later.
module serial_disk #(
    parameter [15:0] DIV   = 278,          // clocks per bit at power-on
    parameter [24:0] RETRY = 16200000      // half a second
) (
    input             clk,
    input             por_n,
    input             rst_n,               // machine reset: drops the client's transfer
    input             off,                 // button: SD card, power-on speed
    output reg        attached,
    output reg        reset_req,
    output reg [15:0] div,

    // client
    input             rd_start,
    input             wr_start,
    input      [31:0] lba,
    output            busy,
    input      [8:0]  baddr,
    input             bwe,
    input      [7:0]  bwdata,
    output reg [7:0]  brdata,

    // link
    input             x_we,
    input      [7:0]  x_wdata,
    input             x_valid,
    input      [7:0]  code,
    input      [7:0]  len,
    output reg        x_req,
    output reg [7:0]  x_code,
    output reg [7:0]  x_len,
    input             x_next,
    output reg [7:0]  x_rdata,
    input             x_done,
    input             tx_idle
);
function [15:0] crc16;
    input [15:0] c;
    input [7:0]  d;
    reg [15:0] x;
    integer k;
    begin
        x = c ^ {d, 8'd0};
        for (k = 0; k < 8; k = k + 1) x = x[15] ? {x[14:0], 1'b0} ^ 16'h1021 : {x[14:0], 1'b0};
        crc16 = x;
    end
endfunction

localparam S_IDLE = 3'd0, S_READ = 3'd1, S_RWAIT = 3'd2, S_WRITE = 3'd3, S_WWAIT = 3'd4;
reg [2:0]  st;
reg [31:0] sector;
reg [7:0]  tag;
reg [3:0]  got;                            // chunks received
reg [1:0]  chunk;                          // chunk being sent
reg [24:0] timer;
assign busy = (st != S_IDLE) || rd_start || wr_start;

// ---- the sector buffer ----
reg  [7:0] buf_ [0:511];
reg  [7:0] txq;
reg  [8:0] rx_a;
reg        rx_w;
reg  [7:0] rx_d;
wire       w_en = rx_w || (bwe && st == S_IDLE);
wire [8:0] w_a = rx_w ? rx_a : baddr;
wire [7:0] w_d = rx_w ? rx_d : bwdata;
reg  [7:0] tx_i;                           // byte of the frame being sent
wire [6:0] tx_off = tx_i[6:0] - 7'd6;
always @(posedge clk) if (w_en) buf_[w_a] <= w_d;
always @(posedge clk) brdata <= buf_[baddr];
always @(posedge clk) txq <= buf_[{chunk, tx_off}];

// ---- receive ----
reg [7:0]  ri, r0, r1;
reg [15:0] rcrc;
reg        xv;                             // x_valid comes with the last byte: one clock later
wire good = xv && rcrc == 16'd0;           // the CRC over data and CRC is 0
wire is_data = (code == 8'h81) && (st == S_RWAIT) && r0 == tag;
always @(posedge clk or negedge por_n) begin
    if (!por_n) begin
        ri <= 8'd0; r0 <= 8'd0; r1 <= 8'd0; rcrc <= 16'hffff; rx_w <= 1'b0; rx_a <= 9'd0; rx_d <= 8'd0; xv <= 1'b0;
    end else begin
        xv <= x_valid;
        rx_w <= 1'b0;
        if (xv) begin ri <= 8'd0; rcrc <= 16'hffff; end
        else if (x_we) begin
            ri <= ri + 8'd1;
            rcrc <= crc16(rcrc, x_wdata);
            if (ri == 8'd0) r0 <= x_wdata;
            if (ri == 8'd1) r1 <= x_wdata;
            // Written before the CRC is known: so never over a good chunk.
            if (is_data && ri >= 8'd2 && ri < 8'd130 && r1 < 8'd4 && !got[r1[1:0]]) begin
                rx_w <= 1'b1; rx_a <= {r1[1:0], ri[6:0] - 7'd2}; rx_d <= x_wdata;
            end
        end
    end
end

// ---- send ----
// x_i-th byte: the header, the sector's data, then the CRC
localparam F_NONE = 3'd0, F_HELLO = 3'd1, F_BAUD = 3'd2, F_READ = 3'd3, F_WRITE = 3'd4;
reg [2:0]  fr;                             // the frame being sent
reg [15:0] tcrc;
reg        do_hello, do_baud, drop;
reg [15:0] new_div;
reg        switching, on_trial;
reg [24:0] trial;
wire [7:0] n_data = x_len - 8'd2;
always @* begin
    if (tx_i == n_data) x_rdata = tcrc[15:8];
    else if (tx_i > n_data) x_rdata = tcrc[7:0];
    else case (fr)
    F_HELLO: case (tx_i[1:0])
        2'd0: x_rdata = 8'd1;
        2'd1: x_rdata = {7'd0, attached};
        2'd2: x_rdata = DIV[15:8];
        2'd3: x_rdata = DIV[7:0];
        endcase
    F_BAUD: x_rdata = tx_i[0] ? new_div[7:0] : new_div[15:8];
    F_READ: case (tx_i[2:0])
        3'd0: x_rdata = tag;
        3'd1: x_rdata = sector[31:24];
        3'd2: x_rdata = sector[23:16];
        3'd3: x_rdata = sector[15:8];
        default: x_rdata = sector[7:0];
        endcase
    default: case (tx_i)
        8'd0: x_rdata = tag;
        8'd1: x_rdata = {6'd0, chunk};
        8'd2: x_rdata = sector[31:24];
        8'd3: x_rdata = sector[23:16];
        8'd4: x_rdata = sector[15:8];
        8'd5: x_rdata = sector[7:0];
        default: x_rdata = txq;
        endcase
    endcase
end

reg [2:0] off_s;
reg [4:0] rst_cnt;
always @(posedge clk or negedge por_n) begin
    if (!por_n) begin
        st <= S_IDLE; sector <= 32'd0; tag <= 8'd0; got <= 4'd0; chunk <= 2'd0; timer <= 25'd0;
        attached <= 1'b0; reset_req <= 1'b0; rst_cnt <= 5'd0; div <= DIV; new_div <= DIV;
        switching <= 1'b0; on_trial <= 1'b0; trial <= 25'd0; do_hello <= 1'b0; do_baud <= 1'b0; drop <= 1'b0;
        x_req <= 1'b0; x_code <= 8'd0; x_len <= 8'd7; fr <= F_NONE; tx_i <= 8'd0; tcrc <= 16'hffff; off_s <= 3'd0;
    end else begin
        // ---- commands from the PC ----
        if (rst_cnt != 5'd0) rst_cnt <= rst_cnt - 5'd1; else reset_req <= 1'b0;
        if (good) begin
            on_trial <= 1'b0;              // the new speed works
            case (code)
            8'h80: if (ri == 8'd3) begin
                attached <= r0[0];
                if (r0[1]) begin reset_req <= 1'b1; rst_cnt <= 5'd31; end
                do_hello <= 1'b1;
            end
            8'h83: if (ri == 8'd4 && {r0, r1} >= 16'd8) begin new_div <= {r0, r1}; do_baud <= 1'b1; end
            8'h81: if (is_data && ri == 8'd132 && r1 < 8'd4) begin
                got[r1[1:0]] <= 1'b1; timer <= 25'd0;
            end
            8'h82: if (st == S_WWAIT && ri == 8'd4 && r0 == tag) st <= S_IDLE;
            default: ;
            endcase
        end

        // ---- the client's sector ----
        case (st)
        S_IDLE: if (rd_start || wr_start) begin
            sector <= lba; tag <= tag + 8'd1; got <= 4'd0; chunk <= 2'd0;
            st <= rd_start ? S_READ : S_WRITE;
        end
        S_RWAIT: begin
            timer <= timer + 25'd1;
            if (got == 4'hf) st <= S_IDLE;
            else if (timer == RETRY) begin tag <= tag + 8'd1; got <= 4'd0; st <= S_READ; end
        end
        S_WWAIT: begin
            timer <= timer + 25'd1;
            if (timer == RETRY) begin tag <= tag + 8'd1; chunk <= 2'd0; st <= S_WRITE; end
        end
        default: ;
        endcase

        // ---- frames to the PC, one at a time ----
        if (x_next) begin
            tx_i <= tx_i + 8'd1;
            if (tx_i < n_data) tcrc <= crc16(tcrc, x_rdata);
        end
        if (x_done) begin
            x_req <= 1'b0; fr <= F_NONE; drop <= 1'b0;
            if (!drop) case (fr)
            F_BAUD: switching <= 1'b1;
            F_READ: if (st == S_READ) begin st <= S_RWAIT; timer <= 25'd0; end
            F_WRITE: if (st == S_WRITE) begin
                chunk <= chunk + 2'd1;
                if (chunk == 2'd3) begin st <= S_WWAIT; timer <= 25'd0; end
            end
            default: ;
            endcase
        end else if (!x_req && !switching && rst_n) begin
            tx_i <= 8'd0; tcrc <= 16'hffff;
            if (do_hello) begin do_hello <= 1'b0; x_req <= 1'b1; fr <= F_HELLO; x_code <= 8'h90; x_len <= 8'd6; end
            else if (do_baud) begin do_baud <= 1'b0; x_req <= 1'b1; fr <= F_BAUD; x_code <= 8'h93; x_len <= 8'd4; end
            else if (st == S_READ) begin x_req <= 1'b1; fr <= F_READ; x_code <= 8'h91; x_len <= 8'd7; end
            else if (st == S_WRITE) begin x_req <= 1'b1; fr <= F_WRITE; x_code <= 8'h92; x_len <= 8'd136; end
        end

        // ---- speed ----
        if (switching && tx_idle) begin
            // the last stop bit is out
            div <= new_div; switching <= 1'b0; on_trial <= (new_div != DIV); trial <= 25'd0;
        end else if (on_trial) begin
            trial <= trial + 25'd1;
            if (trial == RETRY) begin div <= DIV; on_trial <= 1'b0; end
        end

        // ---- machine reset, button ----
        if (!rst_n) begin
            st <= S_IDLE;
            if (x_req && (fr == F_READ || fr == F_WRITE)) drop <= 1'b1;
        end
        off_s <= {off_s[1:0], off};
        if (off_s[2]) begin attached <= 1'b0; div <= DIV; on_trial <= 1'b0; st <= S_IDLE; if (x_req) drop <= 1'b1; end
    end
end
endmodule
