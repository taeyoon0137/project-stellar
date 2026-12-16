# Developer guides

**English** · [한국어](README.ko.md "한국어 안내서 열기")

These guides explain how the code works. Each guide identifies the revision it describes and separates observed behavior from plans.

Use the [technical architecture](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md "Read about technical architecture") for implementation decisions, the [decision records](../adr/ "Read about decision records") for their rationale and the [implementation plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md "Read about implementation plan") for scope. When code and a guide disagree on current behavior, follow the code and update the guide. Update both languages with relevant code changes.

## Guides

| Guide | Coverage | Reference |
| --- | --- | --- |
| [Stellar CLI](stellar-cli.md "Read about Stellar CLI") | Headless commands, JSON output, exit codes, [CLI plans (ADR-0005)](../adr/ADR-0005-agent-tool-layers.md "Read about CLI plans (ADR-0005)") and [reading a trusted project through MCP](stellar-cli.md#read-a-trusted-project-through-mcp "Read about reading a trusted project through MCP") | [Inspect example revision 993d7d0](https://github.com/taeyoon0137/project-stellar/commit/993d7d0603b6ce857fec9d0032295dfe247bf95a "Read about Inspect example revision 993d7d0"), [MCP example revision bc5b2db2](https://github.com/taeyoon0137/project-stellar/commit/bc5b2db2a5553f43a8fb7d6812920436a1a29eb8 "Read about MCP example revision bc5b2db2") |
| [Generated code](generated-code.md "Read about Generated code") | One-way exports, file notices, user files and why code cannot be imported | [Render and export decision (ADR-0142)](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md "Read about Render and export decision (ADR-0142)") |
| [Crate map](crate-map.md "Read about Crate map") | Responsibilities, modules, allowed and actual dependencies, and key decisions for the 32 workspace members at this revision | [Crate map revision 939d142](https://github.com/taeyoon0137/project-stellar/commit/939d142fd7c796fb2b81bd1d6d32c339bdbd311c "Read about Crate map revision 939d142") |

## Related documents

- [Crate dependency graph](../architecture/crate-dependency-graph.md "Read about Crate dependency graph")
- [ADR-0005 on the three layers of agent tools](../adr/ADR-0005-agent-tool-layers.md "Read about ADR-0005 on the three layers of agent tools")
- [Stellar file format](../spec/stellar-format.md "Read about Stellar file format")
