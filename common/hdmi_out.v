// hdmi_out.v - the HDMI connector of the Tang Nano 20K: its clocks (27 MHz
// pixel clock and 135 MHz for the serializers, from the crystal) and the
// four differential pairs. The signal is DVI (no audio, no info frames).
// Gowin primitives; not used in the simulation.
// GPL-3.0-or-later.
module hdmi_out (
    input         clk_27m,         // the crystal
    output        pclk,
    output        prst_n,
    input  [23:0] rgb,
    input         hsync,
    input         vsync,
    input         de,
    output        tmds_clk_p,
    output        tmds_clk_n,
    output [2:0]  tmds_d_p,        // blue, green, red
    output [2:0]  tmds_d_n
);
wire clk5, lock;
pll_135m pll5 (.clkout(clk5), .lock(lock), .clkin(clk_27m));
CLKDIV #(.DIV_MODE("5"), .GSREN("false")) div5 (.CLKOUT(pclk), .HCLKIN(clk5), .RESETN(lock), .CALIB(1'b1));

reg [3:0] rs;
always @(posedge pclk or negedge lock) if (!lock) rs <= 4'd0; else rs <= {rs[2:0], 1'b1};
assign prst_n = rs[3];

wire [9:0] q0, q1, q2;
tmds_encoder eb (.clk(pclk), .rst_n(prst_n), .d(rgb[7:0]),   .c({vsync, hsync}), .de(de), .q(q0));
tmds_encoder eg (.clk(pclk), .rst_n(prst_n), .d(rgb[15:8]),  .c(2'b00), .de(de), .q(q1));
tmds_encoder er (.clk(pclk), .rst_n(prst_n), .d(rgb[23:16]), .c(2'b00), .de(de), .q(q2));

wire [39:0] par = {10'b0000011111, q2, q1, q0};
wire [3:0]  ser;
genvar g;
generate for (g = 0; g < 4; g = g + 1) begin : lane
    OSER10 #(.GSREN("false"), .LSREN("true")) s (
        .Q(ser[g]), .PCLK(pclk), .FCLK(clk5), .RESET(!prst_n),
        .D0(par[g*10+0]), .D1(par[g*10+1]), .D2(par[g*10+2]), .D3(par[g*10+3]), .D4(par[g*10+4]),
        .D5(par[g*10+5]), .D6(par[g*10+6]), .D7(par[g*10+7]), .D8(par[g*10+8]), .D9(par[g*10+9]));
end endgenerate
ELVDS_OBUF bufc (.I(ser[3]), .O(tmds_clk_p), .OB(tmds_clk_n));
ELVDS_OBUF buf0 (.I(ser[0]), .O(tmds_d_p[0]), .OB(tmds_d_n[0]));
ELVDS_OBUF buf1 (.I(ser[1]), .O(tmds_d_p[1]), .OB(tmds_d_n[1]));
ELVDS_OBUF buf2 (.I(ser[2]), .O(tmds_d_p[2]), .OB(tmds_d_n[2]));
endmodule
