// tb_term.v - the terminal and the TMDS encoders alone, for Verilator.
module tb_term (
    input        clk,
    input        rst_n,
    input        in_valid,
    input  [7:0] in_data,
    output       in_ready,
    input        pclk,
    output [9:0] q0, q1, q2
);
wire [23:0] rgb;
wire hsync, vsync, de;
term80x25 #(.FONT_HEX("font8x16.hex")) t (
    .clk(clk), .rst_n(rst_n), .in_valid(in_valid), .in_data(in_data), .in_ready(in_ready),
    .pclk(pclk), .prst_n(rst_n), .rgb(rgb), .hsync(hsync), .vsync(vsync), .de(de));
tmds_encoder e0 (.clk(pclk), .rst_n(rst_n), .d(rgb[7:0]), .c({vsync, hsync}), .de(de), .q(q0));
tmds_encoder e1 (.clk(pclk), .rst_n(rst_n), .d(rgb[15:8]), .c(2'b00), .de(de), .q(q1));
tmds_encoder e2 (.clk(pclk), .rst_n(rst_n), .d(rgb[23:16]), .c(2'b00), .de(de), .q(q2));
endmodule
