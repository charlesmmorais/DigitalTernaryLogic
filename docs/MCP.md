# MCP server

`dtl-mcp` lets an AI model design balanced-ternary circuits, check them,
simulate them and save them into a Digital Ternary Logic project. It speaks
MCP over stdio and is built with [FlyMCPRust](https://crates.io/crates/flymcprust).

## Get the server

Download a release archive from the
[Releases](https://github.com/charlesmmorais/DigitalTernaryLogic/releases)
page: `dtl-mcp` (`dtl-mcp.exe` on Windows) is inside. Or build it:

```bash
cargo build --release -p dtl-mcp
```

The binary is then `target/release/dtl-mcp`.

## Connect a client

**Claude Code**

```bash
claude mcp add digital-ternary-logic -- <repo>\target\release\dtl-mcp.exe --project MyProject
```

**Claude Desktop** (`claude_desktop_config.json`)

```json
{
  "mcpServers": {
    "digital-ternary-logic": {
      "command": "C:\\path\\to\\DigitalTernaryLogic\\target\\release\\dtl-mcp.exe",
      "args": ["--project", "MyProject"]
    }
  }
}
```

`--project` is optional. It sets the project used when a tool call names
none; it can also be given in the `DTL_PROJECT` environment variable.
`--projects-dir` changes where projects are looked up (by default, the same
folder the app uses).

## What the model gets

| Tool | Does |
| --- | --- |
| `list_chips` | Chips available to a circuit (built-ins and project chips), with pins in argument order |
| `check_circuit` | Compiles `.dtl` text without saving; returns every error with its line, or the pins of each chip |
| `truth_table` | Every input combination and the outputs (up to 6 input trits) |
| `verify_circuit` | Checks a rule such as `S + 27*COUT == X + Y + CIN` for every input combination (up to 10 input trits) and lists the failures |
| `test_circuit` | Runs input/expected-output cases in order on one simulation (state carries over, for sequential circuits). With `clock` set to the clock input, each case is one full clock cycle (-1, 0, +1, 0) |
| `save_circuit` | Saves the chips into the project and writes the source to `Circuits/` |
| `get_chip` | A project chip as `.dtl` text, ready to edit |
| `delete_chip` | Removes a project chip |
| `list_projects`, `create_project` | Projects |

| Resource | Content |
| --- | --- |
| `dtl://docs/format` | The [format reference](DTL-FORMAT.md) |
| `dtl://examples/arithmetic` | A ternary full adder built from the five gates |
| `dtl://examples/storage` | Tested latch, flip-flop and registers |
| `dtl://docs/t27` | Spec and build plan of the T27 computer |

The prompt `design_chip(goal)` walks the model through the workflow:
read the reference → list chips → write → check → test → save.

## Working with the app

`save_circuit` writes the source into the project's `Circuits/` folder. If the
app has that project open, it imports the chips within a second. Otherwise
they are in the library the next time the project opens.

## Updating the server

A client keeps the server process running. After rebuilding `dtl-mcp`, restart
the client (for the Claude app, quit and reopen it) so it starts the new
binary; until then, tool calls still run the old one. On Windows the build
cannot overwrite a running `dtl-mcp.exe`, so stop the client first.

## Safety

- The model can only name projects inside the projects folder; paths are
  rejected.
- Sources are limited to 1 MiB, truth tables to 729 rows, test runs to 2000
  cases.
- Only `save_circuit`, `delete_chip` and `create_project` write files; they
  are marked as such for the client.
