create_clock -name clk_27m -period 37.037 [get_ports {clk_27m}]
create_generated_clock -name clk -source [get_ports {clk_27m}] -multiply_by 6 -divide_by 5 [get_pins {pll/rpll_inst/CLKOUT}]
create_generated_clock -name clk5 -source [get_ports {clk_27m}] -multiply_by 5 [get_pins {hdmi/pll5/rpll_inst/CLKOUT}]
create_generated_clock -name pclk -source [get_pins {hdmi/pll5/rpll_inst/CLKOUT}] -divide_by 5 [get_pins {hdmi/div5/CLKOUT}]
set_clock_groups -asynchronous -group [get_clocks {clk}] -group [get_clocks {clk5 pclk}]
// cpu09p's registers change only while hold is low, and mc09_soc.v lets hold
// go low at most every second clock (CPU_DIV = 2): a path from one of them to
// another has two clocks. The same holds for the ICE's record of why the CPU
// stopped, which is taken when the CPU advances (cpu_adv = !hold).
// Not for the memory requests: they use the address one clock after it changes.
set_multicycle_path -from [get_regs {soc/cpu/*}] -to [get_regs {soc/cpu/*}] -setup -end 2
set_multicycle_path -from [get_regs {soc/cpu/*}] -to [get_regs {soc/cpu/*}] -hold -end 1
set_multicycle_path -from [get_regs {soc/cpu/*}] -to [get_regs {soc/ice/cause* soc/ice/w_* soc/ice/halt_req*}] -setup -end 2
set_multicycle_path -from [get_regs {soc/cpu/*}] -to [get_regs {soc/ice/cause* soc/ice/w_* soc/ice/halt_req*}] -hold -end 1
