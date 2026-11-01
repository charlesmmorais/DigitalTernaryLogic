# The `.dtl` circuit format

`.dtl` is a plain-text way to describe chips for **Digital Ternary Logic**. It
is meant to be written by people and by AI models. A `.dtl` file holds logic
only: ids, positions, sizes and wire paths are generated when it is imported.

This document is the complete reference. If you are an AI model asked to build
a circuit, read it all, write a `.dtl` file, then check and test it with
the MCP tools `check_circuit` and `truth_table` / `test_circuit` (or the `dtl`
command line, see [Workflow](#7-workflow)) and fix what they report.

## 1. Values

Every wire carries **trits** in balanced ternary. Each trit is `-1`, `0` or
`+1` (written `-`, `0`, `+` in tables). A pin carries 1, 3 or 6 trits:

| Width | Values | Like |
| --- | --- | --- |
| 1 | -1 … +1 | a bit |
| 3 | -13 … +13 | a nibble |
| 6 | -364 … +364 | a byte (a "tryte") |

In a multi-trit value, trit 0 is the least significant:
`value = t0 + 3·t1 + 9·t2 + …`. For example 7 = `+-+` (9 − 3 + 1).

A pin with no driver is *disconnected*. Gates read a disconnected input as `0`.

**Booleans.** Where a chip needs a yes/no signal (enable, write, reset, clock),
`+1` means yes and anything else means no. Keys and buttons output `+1` /
`-1`; `CLOCK` cycles `+1, 0, -1, 0`.
By convention, logic built on top uses `+1` for true and `-1` for false.

## 2. The five gates

Everything can be built from these (they are functionally complete together
with constants):

| Gate | Inputs | Output |
| --- | --- | --- |
| `MIN(a, b)` | 2 | the smaller trit (ternary AND) |
| `MAX(a, b)` | 2 | the larger trit (ternary OR) |
| `NEG(x)` | 1 | `-x` |
| `PTI(x)` | 1 | `-1` if x = +1, otherwise `+1` |
| `NTI(x)` | 1 | `+1` if x = -1, otherwise `-1` |

Truth tables (row = first input, column = second):

```text
MIN  -  0  +        MAX  -  0  +        x   NEG  PTI  NTI
 -   -  -  -         -   -  0  +        -    +    +    +
 0   -  0  0         0   0  0  +        0    0    +    -
 +   -  0  +         +   +  +  +        +    -    -    -
```

Useful derived signals: `NEG(PTI(x))` is `+1` exactly when x = +1;
`NTI(x)` is `+1` exactly when x = -1.

## 3. File structure

A file contains one or more chips. Later chips may use earlier ones, and any
chip already in the project.

```text
# comment (also: // comment)
chip NAME
  colour 4caf7a          # optional, 6 hex digits
  in  A, B, DATA:6       # inputs; ":3" / ":6" sets the width (default 1)
  out SUM, CARRY         # outputs
  ...statements...
end
```

- Names are case-sensitive for signals and case-insensitive for chips. Chip and
  pin names are stored in upper case.
- A name that is not a plain identifier (letters, digits, `_`) must be quoted:
  `"PIXEL IN"`, `"OUT 2"`, `"3-STATE BUFFER"`.
- Statements end at the end of the line. Inside `( )` and `[ ]` you may break
  lines freely.

## 4. Statements

| Statement | Meaning |
| --- | --- |
| `name = CHIP(args)` | Place a chip and call it `name` |
| `name = signal` | Give a signal another name (an alias) |
| `name = +1` / `0` / `-1` | Name a constant |
| `OUT = expr` | Drive output `OUT` with `expr` |
| `CHIP(args)` | Place a chip whose outputs you do not need (e.g. a display) |
| `wire signal -> target` | Extra wire; `target` is an output or `chip.INPUT` |

`expr` is a signal, a constant or a chip call. Calls nest:
`OUT = NEG(MIN(A, B))`.

### Signals

| Form | Meaning |
| --- | --- |
| `A` | input `A`, an alias, or the **only** output of chip `A` |
| `h.S` | output `S` of chip `h` |
| `h."OUT 2"` | quoted output name |
| `h.0` | output by position (0 = first) |

A nested call (`MIN(NEG(A), B)`) must have exactly one output. For chips with
several outputs, name the chip and pick the pin: `h = HALF_ADD(A, B)` then `h.S`.

**Outputs cannot be read** inside the chip. Compute the value under a name,
then assign it: `q = ...` then `Q = q`.

**Order does not matter**: a name may be used before the line that defines it.
That is how feedback loops (latches, memory) are written:

```text
q = MAX(SET, MIN(q, KEEP))   # q feeds itself
Q = q
```

### Arguments

Arguments are positional, in the order of the chip's input pins (see
`list_chips` or `dtl chips`), or named with `PIN=signal`. `_` leaves an input unconnected.

```text
b = "3-STATE BUFFER"(DATA, EN)          # positional
b = TRISTATE(IN=DATA, ENABLE=EN)        # named (TRISTATE is an alias)
r = RAM(ADDR, DATA, WRITE=W, CLOCK=CLK) # RESET left unconnected
```

Widths must match exactly. Use the split and merge chips to change width.

### Constants

`+1` (or `+`), `0` and `-1` (or `-`) are 1-trit constants. Wider constants are
built with merge chips: `1-3TRIT(+1, 0, -1)` is 9 − 1 = 8.

### Options

Some chips take settings after `with`:

| Chip | Option | Example |
| --- | --- | --- |
| `KEY` | `key=<letter or digit>` | `k = KEY() with key=A` |
| `PULSE` | `width=<steps 1..10000>` | `p = PULSE(T) with width=20` |
| `ROM` | `data=[values]` (balanced, ±265720, up to 729) | `r = ROM(ADDR) with data=[1, -5, 300]` |

### Multiple drivers

Several wires may drive the same input (use `wire`). Normally only one should
be connected at a time, through `3-STATE BUFFER`s; real conflicts resolve at
random to MIN or MAX each step.

### Memory and clocks

- **Start-up:** a feedback loop (latch, flip-flop, register) starts at 0
  before anything is stored. Use `IS_POS(q)` instead of `q` where 0 must
  count as "off".
- **Latches are transparent:** while a latch is open (its enable at +1, or
  the clock at -1 for the master of a flip-flop) it follows its input, so
  if the input changes several times, the last value is the one kept.
- **Two-phase clock:** registers take their inputs while `CLK` is -1 and
  change their outputs when it reaches +1; `CLK` = 0 closes every latch.
  `examples/storage.dtl` shows the pattern. To test a clocked chip, call
  `test_circuit` with `clock` set to its clock input: each case is then one
  full cycle.

## 5. Built-in chips

Inputs and outputs in pin order. `:3`/`:6` give the width; other pins are 1
trit. Aliases in parentheses.

| Chip | Inputs | Outputs | Notes |
| --- | --- | --- | --- |
| `MIN`, `MAX` | `A`, `B` | `OUT` | |
| `NEG`, `PTI`, `NTI` | `IN` | `OUT` | |
| `"3-STATE BUFFER"` (`TRISTATE`) | `IN`, `ENABLE` | `OUT` | passes IN when ENABLE = +1, else disconnected |
| `CLOCK` | — | `CLK` | cycles +1, 0, -1, 0 (speed set in the app): two non-overlapping phases, see `examples/storage.dtl` |
| `PULSE` | `IN` | `PULSE` | +1 for `width` steps after IN becomes +1, else -1 |
| `KEY` | — | `OUT` | +1 while the key is held, else -1 |
| `BUTTON` | — | `OUT` | +1 while the mouse holds it down, else -1; shown on the chip's face. Stays -1 in `truth_table` / `test_circuit`: test with an input pin instead |
| `RAM-6` (`RAM`) | `ADDRESS:6`, `DATA:6`, `WRITE`, `RESET`, `CLOCK` | `OUT:6` | 729 words; writes/resets on the clock's rise to +1 |
| `"ROM 729×12"` (`ROM`) | `ADDRESS:6` | `"OUT B":6`, `"OUT A":6` | 12-trit words; B = high 6 trits |
| `3-1TRIT` | `IN:3` | `"OUT 2"`, `"OUT 1"`, `"OUT 0"` | split; `"OUT 0"` is trit 0 |
| `6-1TRIT` | `IN:6` | `"OUT 5"` … `"OUT 0"` | split |
| `6-3TRIT` | `IN:6` | `"OUT 1":3`, `"OUT 0":3` | split; `"OUT 1"` = high half |
| `1-3TRIT` | `"IN 2"`, `"IN 1"`, `"IN 0"` | `OUT:3` | merge; first argument is the top trit |
| `1-6TRIT` | `"IN 5"` … `"IN 0"` | `OUT:6` | merge |
| `3-6TRIT` | `"IN 1":3`, `"IN 0":3` | `OUT:6` | merge; first argument is the high half |
| `7-SEGMENT` (`SEG7`) | `A` … `G` | — | each segment shows -1 (red), 0 (off), +1 (blue) |
| `LED` | `IN` | — | +1 blue, 0 dark, -1 red |
| `"DOT DISPLAY"` (`DOT_DISPLAY`) | `ADDRESS:6`, `"PIXEL IN"`, `RESET`, `WRITE`, `REFRESH`, `CLOCK` | `"PIXEL OUT"` | 27×27, pixel -1 black, 0 grey, +1 white |
| `"RGB DISPLAY"` (`RGB_DISPLAY`) | `ADDRESS:6`, `RED:3`, `GREEN:3`, `BLUE:3`, `RESET`, `WRITE`, `REFRESH`, `CLOCK` | `"R OUT":3`, `"G OUT":3`, `"B OUT":3` | 27×27, 27 levels per channel |
| `BUZZER` | `PITCH:6`, `VOLUME:3` | — | |

**Display addresses.** For `DOT DISPLAY` and `RGB DISPLAY`, `ADDRESS` is
`X + 27·Y`: the low 3 trits are the column X (-13 left … +13 right) and the
high 3 trits the row Y (-13 **top** … +13 bottom), so `3-6TRIT(Y, X)` builds
it. `WRITE` stores into a hidden buffer and `REFRESH` copies it to the
screen, both when `CLOCK` rises to +1. Pixels start at 0 (grey on the RGB
display). [`examples/bandeira.dtl`](../examples/bandeira.dtl) draws a picture
from a ROM.

Displays used inside a chip are shown on that chip's body automatically.
Buses and the `IN-n`/`OUT-n` pin chips belong to the editor and cannot be used
in text (declare pins with `in`/`out`).

## 6. Example

The file [`examples/arithmetic.dtl`](../examples/arithmetic.dtl) builds a
balanced-ternary full adder from the five gates. Its core:

```text
chip HALF_ADD
  in  A, B
  out S, C
  plus  = MIN(IS_POS(B), INC(A))
  minus = MIN(IS_NEG(B), DEC(A))
  same  = MIN(IS_ZERO(B), A)
  S = MAX(same, MAX(plus, minus))
  C = MAX(MIN(A, B), MIN(MAX(A, B), 0))
end

chip FULL_ADD
  in  A, B, CIN
  out S, COUT
  h1 = HALF_ADD(A, B)
  h2 = HALF_ADD(h1.S, CIN)
  S = h2.S
  hc = HALF_ADD(h1.C, h2.C)
  COUT = hc.S
end
```

The pattern `MAX(MIN(cond1, v1), MIN(cond2, v2), …)` is a ternary
multiplexer: when each `cond` is +1 or -1 and exactly one is +1, the result is
the matching `v`.

## 7. Workflow

The same steps are available as MCP tools (server `dtl-mcp`) and as the `dtl`
command line:

| Step | MCP tool | Command line |
| --- | --- | --- |
| What can I use? | `list_chips` | `dtl chips -p MyProject` |
| Validate | `check_circuit` | `dtl check adder.dtl -p MyProject` |
| All input combinations | `truth_table` | `dtl table adder.dtl FULL_ADD` |
| A rule for every input combination | `verify_circuit` | `dtl verify adder.dtl ADD3 "S + 27*COUT == X + Y + CIN"` |
| Chosen cases, sequential circuits | `test_circuit` | — |
| Save into the project | `save_circuit` | `dtl import adder.dtl -p MyProject` |
| A project chip as text | `get_chip` | `dtl export FULL_ADD -p MyProject` |
| Projects | `list_projects`, `create_project` | `dtl projects`, `dtl new MyProject` |

Command-line examples:

```bash
dtl chips -p MyProject            # what can I use? (built-ins + project chips)
dtl check adder.dtl -p MyProject  # syntax, names, widths
dtl table adder.dtl FULL_ADD      # every input combination and the outputs
dtl import adder.dtl -p MyProject # save into the project
dtl export FULL_ADD -p MyProject  # any project chip back to .dtl
dtl new MyProject                 # create a project
dtl organize -p MyProject         # group the bottom bar by .dtl file
```

Errors look like `adder.dtl:12: error: width mismatch: …` and say how to fix
the problem.

**With the app open**, use MENU → Import .dtl… to pick a file anywhere, or
save the file into the project's `Circuits/` folder (MENU → Open Circuits
Folder). The app compiles
it within a second and adds the chips to the library and bottom bar. If the
file has errors, a window lists them; fix the file and save again.

A file is re-imported only when it changes, and re-importing replaces the
chips it defines, including any layout changes made in the editor. Pins keep
their ids when a chip is re-imported (they are matched by name), so chips
that use it stay wired even if pins are added. A file with one chip appears in
the bottom bar's CIRCUITS group; a file with several chips gets a group named
after the file.

In the app, new pins and wires use the Ternary colour: +1 blue, 0 grey,
-1 red.

## 8. Rules for `verify_circuit`

`verify_circuit` (and `dtl verify`) checks a combinational chip against a
rule for **every** input combination, up to 10 input trits (59,049
combinations), and reports how many fail plus up to 20 examples spread over
them.

A rule compares two integer expressions over pin names with `==` or `!=`.
Separate several rules with `;`: all must hold. Values are balanced integers
(a 3-trit pin goes from -13 to 13). Quote pin names with spaces: `"OUT 2"`.

| Function | Value |
| --- | --- |
| `+ - *`, `( )` | integer arithmetic |
| `min(a, b, ...)`, `max(a, b, ...)` | smallest / largest |
| `sign(x)`, `abs(x)` | -1, 0 or +1; absolute value |
| `wrap(x, n)` | `x` wrapped into the range of `n` trits (overflow, as the hardware does) |
| `tmin(a, b)`, `tmax(a, b)` | trit-by-trit MIN / MAX of two values |
| `trit(x, i)` | trit `i` of `x` (0 = least significant) |
| `select(s, n, z, p)` | `n`, `z` or `p` when `s` is < 0, = 0 or > 0 |

| Chip | Rule |
| --- | --- |
| adder | `S + 27*COUT == X + Y + CIN` |
| incrementer | `Y == wrap(X + 1, 3)` |
| 3-way mux | `Y == select(SEL, N, Z, P)` |
| equality | `E == select(abs(X - Y), 1, 1, -1)` |
| sign and range | `S == sign(X); abs(S) != 2` |

## 9. Grammar

```text
file      = { chip } ;
chip      = "chip" NAME NL { stmt NL } "end" NL ;
stmt      = ("in" | "out") port { "," port }
          | "colour" HEX6
          | "wire" expr "->" signal
          | NAME "=" expr [ options ]
          | call [ options ] ;
port      = NAME [ ":" ("1" | "3" | "6") ] ;
expr      = call | signal | constant ;
call      = CHIPNAME "(" [ arg { "," arg } ] ")" ;
arg       = [ NAME "=" ] ( expr | "_" ) ;
signal    = NAME [ "." ( NAME | INDEX ) ] ;
constant  = "+1" | "+" | "0" | "-1" | "-" ;
options   = "with" option { "," option } ;
option    = NAME "=" ( NAME | INTEGER | "[" [ INTEGER { "," INTEGER } ] "]" ) ;
NAME      = identifier | '"' text '"' ;
CHIPNAME  = NAME | word with '-' such as RAM-6, 3-1TRIT ;
```
