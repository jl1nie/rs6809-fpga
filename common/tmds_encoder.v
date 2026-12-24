// tmds_encoder.v - one DVI 1.0 TMDS channel: 8 bits (or two control bits
// while de is low) to 10, bit 0 sent first. Two clocks of latency.
// GPL-3.0-or-later.
module tmds_encoder (
    input            clk,
    input            rst_n,
    input      [7:0] d,
    input      [1:0] c,
    input            de,
    output reg [9:0] q
);
function [3:0] ones;
    input [7:0] x;
    ones = {3'd0, x[0]} + {3'd0, x[1]} + {3'd0, x[2]} + {3'd0, x[3]}
         + {3'd0, x[4]} + {3'd0, x[5]} + {3'd0, x[6]} + {3'd0, x[7]};
endfunction

// fewer transitions: XOR or XNOR chain
wire [3:0] n1d = ones(d);
wire       xnor_ = (n1d > 4'd4) || (n1d == 4'd4 && !d[0]);
wire [8:0] m;
assign m[0] = d[0];
genvar g;
generate for (g = 1; g < 8; g = g + 1) begin : chain
    assign m[g] = m[g-1] ^ d[g] ^ xnor_;
end endgenerate
assign m[8] = !xnor_;

reg [8:0] qm;
reg [1:0] c1;
reg       de1;
reg signed [5:0] diff;                 // ones - zeros in qm[7:0]
wire signed [5:0] n1m = {2'b00, ones(m[7:0])};

// DC balance
reg signed [5:0] disp;
wire signed [5:0] two_m = qm[8] ? 6'sd2 : 6'sd0;
wire signed [5:0] two_n = qm[8] ? 6'sd0 : 6'sd2;
always @(posedge clk or negedge rst_n) begin
    if (!rst_n) begin
        qm <= 9'd0; c1 <= 2'b11; de1 <= 1'b0; diff <= 6'sd0; disp <= 6'sd0; q <= 10'b1010101011;
    end else begin
        qm <= m; c1 <= c; de1 <= de;
        diff <= n1m + n1m - 6'sd8;
        if (!de1) begin
            disp <= 6'sd0;
            case (c1)
            2'b00: q <= 10'b1101010100;
            2'b01: q <= 10'b0010101011;
            2'b10: q <= 10'b0101010100;
            2'b11: q <= 10'b1010101011;
            endcase
        end else if (disp == 6'sd0 || diff == 6'sd0) begin
            q <= {!qm[8], qm[8], qm[8] ? qm[7:0] : ~qm[7:0]};
            disp <= qm[8] ? disp + diff : disp - diff;
        end else if ((disp > 6'sd0) == (diff > 6'sd0)) begin
            q <= {1'b1, qm[8], ~qm[7:0]};
            disp <= disp + two_m - diff;
        end else begin
            q <= {1'b0, qm[8], qm[7:0]};
            disp <= disp - two_n + diff;
        end
    end
end
endmodule
