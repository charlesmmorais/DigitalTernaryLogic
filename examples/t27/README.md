# T27, a balanced-ternary front-panel computer

`t27.dtl` is a small computer in the spirit of the Altair 8800, sized like a
4-bit machine: 3-trit data (-13 … +13), 27 words of 6-trit memory and an
instruction set of 15 instructions. The specification, with the instruction
set and example programs, is in [`docs/T27.md`](../../docs/T27.md).

It was designed chip by chip by an AI model through the `dtl-mcp` server, each
chip tested before it was used. The file holds 29 chips, bottom-up, all built
from the five gates (MIN, MAX, NEG, PTI, NTI) plus RAM, ROM, LEDs, buttons and
a clock. `crates/dtl-core/tests/t27_example.rs` runs it.

| Chip | What it is | Basic gates |
| --- | --- | ---: |
| `D_LATCH` … `REG3` | storage, clocked by the two-phase ternary clock | — |
| `ALU_CORE` | add, subtract, trit-wise MIN/MAX, negate | ~381 |
| `T27_CORE` | the processor: fetch/execute, registers, control | ~1490 |
| `T27_SYS` | processor + RAM + front-panel logic | ~1730 |
| `T27` | the computer with its panel: clock, 4 buttons, 21 LEDs | — |
| `T27_ROMTEST_COUNT`, `T27_ROMTEST_ADD` | the processor running a program from ROM | — |

## Load it

```bash
cargo run --release -p dtl-cli -- new T27Lab
cargo run --release -p dtl-cli -- import examples/t27/t27.dtl -p T27Lab
```

Or copy `t27.dtl` into a project's `Circuits/` folder while the app is open.

## Use it

1. Open the project in the app and place the **T27** chip. Wire input pins to
   `ADDR` (3 trits), `DATA` (6 trits) and `RUN`.
2. With `RUN` off, press **RESET**.
3. Set `ADDR` to 0 and press **EXAMINE**: `PC` shows the address.
4. For each word of the program, set `DATA` and press **DEPOSIT**: the word is
   stored and `PC` moves on.
5. **EXAMINE** 0 again, then set `RUN` to +1. Results appear on `OUT`; the
   HALT LED lights at the end. With `RUN` off, **STEP** runs one instruction.

LEDs show one trit each: blue +1, dark 0, red -1. Wires use the same scheme
(+1 blue, 0 grey, -1 red). The clock runs at the project's clock speed; set
it in the top bar.

Countdown from 5 (OUT shows 5, 4, 3, 2, 1): deposit `140, 275, 0, -27, -27,
324, 161, 301` from address 0.
