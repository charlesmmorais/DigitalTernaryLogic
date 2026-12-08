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
Keys and buttons give `+1` while held and `-1` otherwise. The CLOCK chip
cycles `+1, 0, -1, 0`, two non-overlapping phases for registers.

## Colours

Pins and wires use the **Ternary** colour by default: **+1 blue, 0 grey,
-1 red**, black when disconnected. LEDs, 7-segment displays, buttons and
multi-trit pin values use the same blue and red.

To give a signal its own colour, right-click a pin → Colour (or a chip →
Output colour). The single-hue themes (Red, Orange, Yellow, Green, Blue,
Violet, Pink, White) show -1 dark, 0 medium and +1 bright. Pins saved before
the Ternary colour existed keep the colour they were saved with.

## Download

Ready-made builds for Windows, Linux and macOS (Apple silicon) are on the
[Releases](https://github.com/charlesmmorais/DigitalTernaryLogic/releases)
page. Each archive holds the app (`digital-ternary-logic`), the command line
(`dtl`), the MCP server (`dtl-mcp`), the docs and the examples. Unzip it and
run `digital-ternary-logic`.

The builds are not signed. On Windows, SmartScreen may warn on first start
(More info → Run anyway). On macOS, clear the quarantine flag once:
`xattr -dr com.apple.quarantine DigitalTernaryLogic-*`.

## Run from source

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
Folder) and the app imports them automatically. A file with one chip goes to
the CIRCUITS group of the bottom bar; a file with several chips gets a group
named after the file.

The `dtl` command-line tool works without the app:

| Command | Does |
| --- | --- |
| `dtl check <file.dtl>` | validate files; print each chip's pins |
| `dtl table <file.dtl> [CHIP]` | truth table |
| `dtl verify <file.dtl> CHIP 'RULE'` | check a rule for every input combination |
| `dtl chips -p <project>` | chips you can use, with their pins |
| `dtl import <file.dtl> -p <project>` | save the chips into a project |
| `dtl export CHIP -p <project>` | a project chip as `.dtl` text |
| `dtl new <project>`, `dtl projects` | create and list projects |
| `dtl organize -p <project>` | group the bottom bar by `.dtl` file |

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
| Pin colour | right-click a pin → Colour; a chip's outputs: right-click it → Output colour |
| Import a `.dtl` file | MENU → Import .dtl… (copies it into `Circuits/` and imports it) |
| Export a chip as text | MENU → Export Chip as .dtl |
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
opens a sample circuit, saves a screenshot and exits. Other development
variables: `DTL_OPEN=<project folder>` with `DTL_CHIP=<name>` opens a chip,
`DTL_SEARCH=<text>` fills the bottom-bar search, `DTL_SCREENSHOT_FRAME=<n>`
delays the screenshot, `DTL_WINDOW=1280x800` sets
the window size, and `DTL_DEMO_ROTATE` / `DTL_DEMO_PRESS` vary the demo.

On Windows a running `.exe` cannot be overwritten: close the app (and restart
the Claude app, which keeps `dtl-mcp` running) before `cargo build --release`.

## Making a release

1. Set `version` in the workspace `Cargo.toml` (for example `0.2.0`), run
   `cargo build` so `Cargo.lock` follows, and commit.
2. Tag and push:

   ```bash
   git tag v0.2.0
   git push origin main v0.2.0
   ```

The `Release` workflow (`.github/workflows/release.yml`) checks that the tag
matches `Cargo.toml`, runs fmt, clippy and the tests, builds the three
platforms and publishes the release with the archives, `SHA256SUMS.txt` and
notes generated from the commits. To rebuild an existing tag, run the
workflow by hand from the Actions tab.

## License

MIT. Based on Digital Logic Sim, Copyright (c) 2025 Sebastian Lague
(see `LICENSE-DLS`).
