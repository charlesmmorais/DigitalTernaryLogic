# Digital Ternary Logic

A balanced-ternary port of Sebastian Lague's
[Digital Logic Sim](https://github.com/SebLague/Digital-Logic-Sim), written in
Rust with [egui](https://github.com/emilk/egui).

Every wire carries trits instead of bits: **-1, 0 or +1** (plus "disconnected").
You build everything from five primitive gates and save your own chips, the
same way as in the original.

| Gate | Function |
| --- | --- |
| MIN | trit-wise minimum (ternary AND) |
| MAX | trit-wise maximum (ternary OR) |
| NEG | standard inverter: x → -x |
| PTI | positive threshold inverter: +1 → -1, otherwise +1 |
| NTI | negative threshold inverter: -1 → +1, otherwise -1 |

Widths are 1, 3 and 6 trits (the counterparts of 1, 4 and 8 bits). `+1` plays
the role of binary "high": enable, write, reset and clock inputs act on `+1`.
Clocks and keys alternate between `+1` and `-1`.

## Run

```bash
cargo run --release -p dtl-app
```

Projects are stored in `Documents/DigitalTernaryLogic/Projects` (Windows) or
`~/.local/share/DigitalTernaryLogic/Projects`; `DTL_PROJECTS_DIR` overrides it.
Projects from the old `%APPDATA%` location are copied over on first start.

## Circuits as text (`.dtl`)

Chips can also be written as text, by hand or by an AI model:

```text
chip TNAND
  in  A, B
  out OUT
  OUT = NEG(MIN(A, B))
end
```

Save `.dtl` files in a project's `Circuits/` folder (MENU → Open Circuits
Folder) and the app imports them automatically. The `dtl` command-line tool
checks files, prints truth tables and imports them without the app:

```bash
cargo run -p dtl-cli -- table examples/arithmetic.dtl FULL_ADD
```

Full reference, written to be handed to an AI: [docs/DTL-FORMAT.md](docs/DTL-FORMAT.md).

## T27: a computer built by an AI

[`examples/t27`](examples/t27) holds T27, a small balanced-ternary computer
with a front panel in the spirit of the Altair 8800 (3-trit data, 27 words of
memory), designed chip by chip by an AI model through the MCP server and
tested at every step. Specification: [docs/T27.md](docs/T27.md).

## MCP server

`dtl-mcp` lets an AI model (Claude Code, Claude Desktop or any MCP client)
design circuits, check them, run truth tables and test cases, and save them
into a project. See [docs/MCP.md](docs/MCP.md) for setup.

```bash
cargo build --release -p dtl-mcp
claude mcp add digital-ternary-logic -- <path>/target/release/dtl-mcp --project MyProject
```

## Controls

| Action | How |
| --- | --- |
| Place a chip | click it in the bottom bar, then click the canvas (Shift keeps placing) |
| Find a chip | type part of its name in the bottom bar's search field, then click it or press Enter |
| Tidy the bottom bar | MENU → Organize Bottom Bar: imported chips are grouped by their `.dtl` file |
| Wire | click a pin, click to add bends, click the target pin (Shift: straight) |
| Branch a wire | click an existing wire |
| Toggle an input | click it (Shift+click goes backwards: +1 → 0 → -1) |
| Press a BUTTON | hold the mouse on its face (drag its border to move it) |
| Select / move | click or drag a box; drag to move (Ctrl snaps to the grid) |
| Delete | Delete / Backspace, or right-click → Delete |
| Undo / redo | Ctrl+Z / Ctrl+Y |
| Duplicate | Ctrl+D |
| Rotate | R (clockwise), Shift+R (counter-clockwise): the selection, or the chip being placed |
| Save chip | Ctrl+S |
| Pan / zoom | middle or right drag / mouse wheel |
| Menu | Esc or the MENU button |

## Workspace

| Crate | Purpose |
| --- | --- |
| `crates/dtl-core` | Engine: trits, simulator, built-in chips, file format, projects |
| `crates/dtl-app` | The editor (eframe/egui) |
| `crates/dtl-cli` | `dtl`: check, simulate, import and export `.dtl` files |
| `crates/dtl-mcp` | MCP server (FlyMCPRust) for AI models |

Development self-check: `DTL_DEMO=1 DTL_SCREENSHOT=shot.bmp cargo run -p dtl-app`
opens a sample circuit, saves a screenshot and exits.

## License

MIT. Based on Digital Logic Sim, Copyright (c) 2025 Sebastian Lague
(see `LICENSE-DLS`).
