# The tool catalogue

Notes for working under `crates/hq-tool-catalogue/`. The root `CLAUDE.md` has the rules that apply everywhere.

## What it is

The one list of HQ's tools. `src/groups.rs` holds `CATALOGUE`, a list of `ToolSpec` groups. Each group says which surface carries it (`Mcp`, `Chat`, `Both`), whether it needs the database, whether the self-management table can withhold it from a turn (`gated`), and one function that builds its tools from `ToolServices`. `build_tools(&services)` walks the list for one surface.

`hq-mcp` (`create_default_registry`) and `hq-agent` (`SessionBuilder::native_tools`) call `build_tools` and nothing else. Neither names a tool factory.

## Adding a tool

1. Write the tool in the crate that fits (`hq-tools`, `hq-tools-web`, and so on).
2. Add it to the group that builds its neighbours in `src/groups.rs`, or add a group. If the MCP server and the chat need it built differently, say so inside the group's function with `services.surface`, not with a second call site.
3. If one more thing from the process (a database, a config, a thread) is needed, add it to `ToolServices` in `src/services.rs` rather than reading a global.

`tests/wiring.rs` fails when a registry names a factory again, when a surface builds one tool twice, and when a tool type in the source is built by no group. A type that is built by hand on purpose goes into `NOT_IN_CATALOGUE` there with its reason.

## What stays outside

The chat's own shell, file and search tools (`hq-agent`'s `AgentTool`s) are not `HqTool`s and stay in `hq-agent`'s builder, beside the sub-agent tools, which need a model provider.
