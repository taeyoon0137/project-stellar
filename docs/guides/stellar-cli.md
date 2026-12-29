# Guide to the `stellar` command

**English** · [한국어](stellar-cli.ko.md "Korean edition of the Stellar CLI guide")

This guide describes the current behavior of the headless `stellar` command (package `stellar-cli` in `tools/stellar-cli`) and the plans for it.
The original `inspect` examples use [commit `993d7d0`](https://github.com/taeyoon0137/project-stellar/commit/993d7d0603b6ce857fec9d0032295dfe247bf95a "Revision used for the inspect examples"). The current command list and the fixed Frame HTML+CSS export path follow the code.
The plans appear separately and draw on [ADR-0005 on tool layers](../adr/ADR-0005-agent-tool-layers.md "Responsibilities of the CLI, MCP and in-app agents") and [Phase XXIV of the implementation plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "Implementation tasks for the headless CLI and Git driver").
If the documentation and the code disagree, the code takes precedence.

## Contents

- [Overview](#overview "How the CLI reads and writes projects without the app")
- [Build and run](#build-and-run "Build the executable and run a command")
- [Commands](#commands "Supported commands, arguments and aliases")
- [Edit Target Profiles, Context and Bindings](#edit-target-profiles-context-and-bindings "Commands and expression inputs for profiles, Context and Bindings")
- [Read a trusted project through MCP](#read-a-trusted-project-through-mcp "Query a trusted project through MCP")
- [Export fixed Frames from a View as HTML and CSS](#export-fixed-frames-from-a-view-as-html-and-css "HTML and CSS export for fixed Frames")
- [Render images and export files](#render-images-and-export-files "Render PNG or SVG and write generated code")
- [Output contract](#output-contract "Output streams and the JSON response envelope")
- [Exit codes](#exit-codes "Command outcomes and their numeric codes")
- [Inspect errors](#inspect-errors "Causes and codes for project inspection errors")
- [Examples](#examples "Sample project and command output")
- [Scripting](#scripting "Read JSON responses in a shell script")
- [Planned scope of ADR-0005 Layer 1](#planned-scope-of-adr-0005-layer-1 "Responsibilities and planned work for the command line")
- [Related code and documents](#related-code-and-documents "Source files and design references for the CLI")

## Overview

- `stellar` is the Layer 1 (L1) tool in [ADR-0005 on tool layers](../adr/ADR-0005-agent-tool-layers.md#1-3계층-구조와-의존-방향 "Responsibilities of the CLI, MCP and in-app agents"). It works independently of AI and uses core crates to access project files
  directly without a running app.
- The Cargo package and library are named `stellar-cli`. The executable is named `stellar`
  (`[[bin]] name = "stellar"` in `tools/stellar-cli/Cargo.toml`).
- The table below and `stellar --help` list the current commands. The read-only `export-web` command produces HTML and CSS
  for fixed Free Frames, Fragments and Rectangles in a specified View.
  These commands can write: `apply`, `migrate`, `flow-source` `put` and `notice`, `component-source` except `check`, `text-source` `export`, `export-project` and `adopt`,
  `css paste`, `style-defaults set`, `git` `stage`, `unstage` and `commit`, `library`, `cache`, `assets`, `diagnostics` `export`, `consent` and `enqueue`,
  `merge-driver`, and any command given an output path (`--output` or `--out-dir`).
  Commands that open a saved project, including read-only ones, first recover a save that was interrupted.
- The CLI runs without the app. Its [direct dependencies](../../tools/stellar-cli/Cargo.toml "Build settings and dependencies of the CLI package") are the internal crates `stellar-ops` and `stellar-diagnostics`.
- Each command writes a single line of JSON to stdout (schema `stellar-cli/result` v1) and human-readable diagnostics to stderr.
  Only help uses plain text on stdout. Usage errors go exclusively to stderr.

## Build and run

```sh
# Build the executable at target/debug/stellar.
cargo build -p stellar-cli

# Build and run in one step.
cargo run -q -p stellar-cli -- --help
```

- Outside the repository, specify the workspace manifest with `cargo run -q --manifest-path <repo>/Cargo.toml -p stellar-cli -- <command>`
  or run the built executable at `target/debug/stellar` directly.
- The macOS shell includes [installer logic](../../apps/macos/Stellar/StellarCommandInstaller.swift "Command installation in the macOS shell"). The examples below assume the command is already on your PATH. See [Distribution and installation](#distribution-and-installation "Plans for macOS distribution and command installation").
- Arguments must be UTF-8. Invalid UTF-8 produces a usage error (64) without a panic.
- Help succeeds in an empty working directory with stdin closed and all environment variables cleared,
  including HOME, PATH, DISPLAY and TMPDIR.

## Commands

Use `stellar <command> [arguments]`. The first argument selects the command. There are no global options.
Run `stellar --help` to see command-specific options.

| Command | Aliases | Arguments | Output |
|---|---|---|---|
| `help` | `--help`, `-h` | None | Plain-text help on stdout, exit code 0 |
| `version` | `--version`, `-V` | None | JSON result on stdout |
| `inspect` | None | `<path> [--structure]` | Project inspection, structure and revision |
| `query` | None | `<path> <target>`, `<design-folder> --source-span <node-id>` | Queries for project, tree, node, tokens, components, individual definitions by component ID and [places that use a component](#component-uses "Find where a component is used"). `--source-span` [finds the source lines of a node](#query-source-span "File and line range of a node in the text source"). |
| `validate` | None | `<path>` | Validation of saved documents |
| `diagnose` | None | `<path> [--kind <kind>]... [--severity info\|warning\|error] [--document <id>\|--project] [--source <id>] [--limit <n>] [--cursor <c>]` | One page of integrity diagnostics, filtered by kind, minimum severity, document or source. Finding diagnostics still exits with 0. |
| `semantic-diff` | None | `<base> <target>` | Semantic differences, with [Flow changes](#flow-changes "Fields and errors of Flow changes") |
| `semantic-merge` | None | `<base> <ours> <theirs>` | In-memory merge and conflicts |
| `migrate` | None | `<path> [--check]` | Schema migration or migration check |
| `diff-summary` | None | `<base> <target> [--output <file>] [--include-content]` | Summary artifact, with [Flow changes](#flow-changes "Fields and errors of Flow changes") |
| `ci` | None | `<path>` | Lockfile, document and migration checks |
| `apply` | None | `<path> <input-file or -> [--dry-run]` | Transaction validation followed by a save or a diff |
| `css` | None | `copy <path> <document-id> <node-id>`, `paste <path> <document-id> <node-id,...> <input-file or -> [--dry-run]` | Copy node properties as CSS longhand declarations, or paste declarations in one transaction. Rejected declarations are skipped with a reason. |
| `style-defaults` | None | `list <path>`, `show <path> [<set>]`, `set <path> <set> [--base <revision>] [--dry-run]`, `resolve <path> <document-id> <node-id>` | List default sets, show their values, change the active set in `stellar.yaml`, or show where a node's layout values come from |
| `context` | None | `<path> <document-id> [--node <node-id> [--instances <id,...>]]` | Component Context declarations and diagnostics. `--node` adds the values resolved at that node. |
| `guides` | None | `<path> <document-id> [--node <Frame-id>]` | Frame guides and layout grids, View variables and Variants. `--node` limits the output to one Frame. |
| `flow-source` | None | `list <project>`, `show <project> <id>`, `compare <project> <id> <scenario> [visit]`, `compare <project> <id> <scenario>,<scenario>[,...]`, `edit-visit <project> <flow> <scenario> <visit> <revision> <scope> <text>`, `notice <project> <caller> <hash> <call> <outcome> <text>`, `put <project> <source> [expected-hash]` | [Read and save a Flow before creating screens](#flow-source "Check the saved hash and preserve undecided copy") |
| `component-source` | None | `create <folder> <name> <id> <root-id>`, `check <folder>`, `resize <file> <source-hash> <width> <height>`, `set-fill <file> <source-hash> none \| <srgb\|display-p3> <r> <g> <b> <a>`, `add-frame <file> <source-hash> <parent-id> <new-id> <name> <width> <height>`, `delete <file> <source-hash>` | Create per-component files, reassemble the library, change root Frame size or fill, add a nested Free Frame, or delete a definition together with its interface file. See [Component source format](../spec/component-source-v1.md "Component file layout and editing rules"). |
| `text-source` | None | `export <project> <new-file>`, `check <file>`, `export-project <project> <new-design-folder>`, `check-project <design-folder>`, `adopt <project>` | Create a single-View text source or check it read-only. See [Syntax and coverage](../spec/text-view-source-v1.md "Single-View syntax and limitations"). `export-project` and `check-project` do the same for the multi-file source of a whole project. `adopt` converts a chunk project without a text source to one under `design/`. |
| `git` | None | `status <path> [--cursor <c>] [--limit <n>]`, `stage\|unstage <path> <target>... [--with <target>]...`, `commit <path> -m <message>` | Git status, staging and commits by semantic unit, in trusted projects only. Required companion changes are reported, not added automatically. There is no push. |
| `library` | None | `add <path> <name> <repository> (--tag\|--branch\|--commit) <value> [--component <id>]...`, `update <path> <name> [(--tag\|--branch\|--commit) <value>] [--allow-orphans] [--dry-run]`, `fetch <path>`, `import <path> <name> <component-id>... [--remove]` | Add or update an external library dependency, download locked libraries to the shared cache, or save external component references in `stellar.yaml` |
| `cache` | None | `status <project>`, `rebuild [--discard-cache-edits] <project>`, `gc <project>`, `migrate [--convert] <project>`, `clean-journal <project> [--all \| <transaction-id>...]` | Inspect, rebuild or clean up the local cache outside Git, or move an old layout into it. `status` also moves an old layout when a text source exists. `migrate --convert` first converts an old chunk project without a text source to one under `design/`, which plain `migrate` refuses to change. `clean-journal` lists preserved save transactions and deletes only the ones you name, or all with `--all`. |
| `assets` | None | `gc <project> [--dry-run]`, `attributes <project>` | Remove unreferenced image records and expired asset files, or add the `.gitattributes` line that turns off line-ending conversion for assets |
| `diagnostics` | None | `preview`, `export --output <file>`, `scan <file>`, `consent [show\|grant\|decline\|revoke]`, `enqueue`, `schema`, with optional `[--data-dir <directory>] [--project <path>]...` | Preview, export or scan local diagnostics, view or change telemetry consent, and queue a preview after consent. `schema` takes no options, `scan` rejects `--data-dir` and `consent` rejects `--project`. Nothing is sent over the network. |
| `merge-driver` | None | `<%O> <%A> <%B> <%P>`, `install <project>`, `resolve <project> [--resolve <number>=<action>]... [--apply]` | Run as a Git merge driver, register the driver for a trusted project, or show and resolve semantic conflicts. When the driver finds semantic conflicts, it also writes a JSON record under `.stellar/merge/`, outside Git, and removes it after a later successful merge of the same file. `resolve` writes only with `--apply` and never continues the merge or commits. |
| `export-web` | `export web` | `<path> <document-id> <View-id> [--frame <Frame-id>] [--variant <Variant-id>]` | HTML and CSS for fixed Free Frames and Rectangles, revision and diagnostics. `--frame` limits the export to one Frame subtree in the View. |
| `export-styles` | `export styles` | `<path> <document-id> <View-id> [--frame <Frame-id>] [--variant <Variant-id>] [--target web\|react-native]` | Layout styles as CSS rules and declarations for `web`, or a StyleSheet module for `react-native` |
| `render` | `export png`, `export svg` | `<path> <document-id> <View-id> --output <file> [--format png\|svg] [options]` | Write a saved View to a PNG or SVG file. See [Render images and export files](#render-images-and-export-files "Render formats and output options"). |
| `export` | None | `png\|svg\|web\|styles\|swiftui\|appkit\|compose <path> <document-id> <View-id> [options]` | Export subcommands. Use `--out-dir` to write generated code to files. |

Running `stellar` alone or specifying an unknown command produces a usage error (64).

`library fetch` downloads exactly the commits in `stellar.lock.yaml`, even if their branch is gone. It changes neither the lock nor `stellar.yaml`.
If a dependency in `stellar.yaml` no longer matches the lock, the command returns `declaration-conflict` (1). Run `library update` for that dependency first.
Content that differs from the locked hash is not added to the cache. If a download fails, the error lists the names of Git settings that can redirect or block it, with addresses replaced by `*`.

<a id="query-source-span"></a>

To find out why a saved element has a particular value, compare the same node in the default View and in a Variant.

```sh
stellar query . values DOCUMENT_UUID VIEW_UUID NODE_UUID
stellar query . values DOCUMENT_UUID VIEW_UUID NODE_UUID --variant VARIANT_UUID
```

Find the property path and final value in `rows`. Follow the token, binding, component definition or override that supplied it. Use `chain` to distinguish repeated uses of a definition. Rows with `kind` set to `diagnostic` explain rejected changes. Use the source location when available and leave unknown line numbers unset.

In a headless MCP session, `document.source_span` still accepts just `node` for a location. For value origins, supply these arguments with real UUIDs. Omit `variant` for the default View.

```json
{"document":"DOCUMENT_UUID","view":"VIEW_UUID","node":"NODE_UUID","variant":"VARIANT_UUID","limit":20}
```

Pass `next_cursor` as `cursor` with the same arguments for the next page. If a source change invalidates the cursor, restart from the first page.

To find where a node is written in the text source, pass the project's `design` folder and the node ID.

```sh
stellar query /path/to/project/design --source-span NODE_UUID
```

The `result` contains `node`, `file` (relative to the `design` folder), `start_line` and `end_line`.
If the text source has no such node, the command returns `source-span-not-found` (66).

The `commands` array in `apply` accepts `set-frame-size` (`node`, `width`, `height`) for Frame dimensions as JSON numbers and
`set-frame-transform` (`node`, `a`, `b`, `c`, `d`, `tx`, `ty`) for a local transform.
After [IX.11.9 on Frame position migration](../task-reports/IX.11.9.md "Separating Frame position from its transform") separates Frame position from its transform, position and `transform` longhand commands will replace `set-frame-transform`.
To change one dimension, use `set-frame-width` (`node`, `width`) or `set-frame-height` (`node`, `height`).
The CLI converts numbers to the model’s `f32` type and rejects values that become infinite. Both `width` and `height` must be nonnegative.
The transform maps `(x, y)` to `(a*x + c*y + tx, b*x + d*y + ty)`. Targeting a node other than a Frame rejects the entire transaction.

Use `replace-text` to change the contents of a Text layer. It takes `node`, integer Unicode scalar offsets `start` and `end`, and a string `text`.
Equal `start` and `end` offsets insert text. An empty `text` deletes the range. An invalid range or node kind rejects the entire transaction.

Use `insert-component-instance` (`parent`, `component`, `source_hash`, `x`, `y`) to place a project component.
The `component` and `source_hash` values are the definition ID and source file hash reported by `stellar query . components`.
The instance becomes the last child of `parent`. Its position `(x, y)` is stored as a translation in the parent’s coordinate system.
If the definition is missing or its source hash has changed when the transaction is applied, the CLI returns `component-source-changed` (65) and writes nothing.

Use `set-property` (`node`, `property`, `value`) to change a single registry property with a CSS value.
The `property` argument accepts a registry name (`width`, `background-color`, `border-top-left-radius`) or a numeric key (`0x010a`).
The `value` argument contains CSS text such as `12px` or `#ff0000`.
The same code path as `stellar css paste` produces the command. Unsupported values and properties return a reason code such as
`unsupported-unit` or `not-applicable`. Bundle keys such as `0x0101` return `bundle-key-reference`.
Numeric keys must belong to the target node. Sending the Shape key `0x0301` (`width`) to a Frame returns `not-applicable`, even though both use the same property name.

In `query node`, `properties[].path` holds a registry name (a CSS longhand or Stellar name). The same applies to `path` on changes
in `semantic-diff` and `apply`. The `key` field gives the numeric key for that path, such as `0x0108`.
Semantic-only keys outside the registry, such as `0xe001` for visibility, also use a numeric `path`.

The CLI follows the app’s [D8 locking rules](../adr/ADR-0070-inspector-css-property-surface.md#decision "Editing restrictions for locked nodes and descendants"). It rejects edits to locked nodes and their descendants.
Use `set-locked` to unlock a node. Handling of root Frames, flow layout parents and hidden ancestors can differ from the app, as described in the last item below.
The check compares the document at the start of the request with the proposed result.

- If a node or any ancestor is locked, commands cannot change its values (name, visibility, size, transform, Text content, modifiers and so on),
  delete it or move it to a different parent. Deleting an unlocked node also fails if it contains a locked descendant.
- Insertions (`insert-component-instance`, canonical `insert-node`, `duplicate-subtree` and similar operations) and moves (`move-node`)
  cannot use a locked node or a node under a locked ancestor as the new parent.
- `set-locked` may change just the `locked` field when no ancestor is locked. Nodes under a locked ancestor can neither be locked nor unlocked.
- Unlocking a node and editing it in the same request also fails. First submit a separate `apply` with `set-locked` and `locked: false`, then edit the node.
- A violation by any command rejects the whole transaction with `rejected-command` (1) and writes nothing. The same check runs under `--dry-run`.
  The command number (`command #n`) in the error message identifies the first command to violate a lock.
- The same rules apply to `component-source` when `resize` or `set-fill` targets a locked root or `add-frame` targets a locked parent or ancestor.
  That command reports its source error `text-source-invalid` (65). The `apply` command uses 1 for all rejected commands, including lock violations,
  following the planned meanings in the table below. The [XXIV.1.2 exit code task](../task-reports/XXIV.1.2.md "Exit codes and the JSON output contract") defines the table and covers whether these codes should match.
- The original locking policy described four separate implementations. `apply` compares results through `locked_change` in `stellar_ops::apply`.
  The app’s properties panel uses `stellar_commands::lock::NodeLock`. The canvas uses the runtime’s `editable_ancestry`.
  The Layers panel, delete and paste operations use runtime checks. All follow [D8 locking rules](../adr/ADR-0070-inspector-css-property-surface.md#decision "Editing restrictions for locked nodes and descendants") but differ for root Frames, flow layout parents and hidden ancestors.
  For example, `apply` and the properties panel allow toggling `locked` on a root Frame. Layers rejects this, so Layers cannot unlock a root locked through the CLI.
  The canvas also rejects moving a node under a hidden ancestor or a flow layout parent, while `apply` allows it.
  Duplicating a subtree with locked descendants (`duplicate-subtree`) is allowed, as in the app’s ⌘D and Option-drag actions ([ADR-0070, decision 5 on locking](../adr/ADR-0070-inspector-css-property-surface.md#decision "Duplication and deletion with locked descendants")).
  [UX.3.11 on shared lock checks](../adr/ADR-0070-inspector-css-property-surface.md#개정2026-11-18-ux311 "Amendment on shared edit permissions") records the shared implementation. The user command validator ([XIX.4.3 Lock checks](../task-reports/XIX.4.3.md "Validation of user edits to locked subtrees")) uses the same check for rejections.

<a id="flow-source"></a>

### Screenless Flow

A caller can specify where to return and what to show before a Stellar project has any screens. Save this sign-up definition as `signup.yaml` outside the project. Use the shared verification Flow ID for `target`. The example uses fictional input names.

```yaml
format: stellar-flow
schema_version: "1"
id: 0195c530-3acd-7bc1-8414-c213f61cb952
name: Sign up
feature: account
entry: joinForm
outcomes: {}
calls:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb953
    at: joinForm
    target: 0195c530-3acd-7bc1-8414-c213f61cb951
    input: {purpose: signUp}
    on:
      verified: {to: joinNext}
      cancelled:
        to: joinForm
        retain: [alias]
        notice: Sign-up verification cancelled.
      expired:
        to: joinForm
        retain: [alias]
        notice: ""
        retry: same-call
```

```sh
stellar flow-source put . ../signup.yaml
stellar flow-source list .
stellar flow-source show . 0195c530-3acd-7bc1-8414-c213f61cb952
```

Omit the hash only for a new ID. For an update, append the entire `result.hash` from `show`. A different saved hash blocks the write. Reads include saved sources only. They cannot see unsaved edits in the app.

- `put` writes one Flow and keeps the saved key order, so a Git diff shows only your edit. If nothing changed, the file keeps its exact bytes. The first edit of a file you formatted by hand rewrites it in the standard format and drops its comments.
- A screen that you add or change under `screens` must be in the saved project. Older broken links do not block an unrelated edit.
- `outcomes` maps direct results to `completion` or `failure`. Callers may handle `cancelled`, a shared failure that definitions cannot redeclare.
- An empty `notice: ""` leaves the wording undecided. Omit `notice` for no message. `retry: same-call` points to the same call site.
- A missing verification definition produces `missing-target` and the call ID in `issues`. `not-directly-declared` marks an outcome that neither the definition nor a Flow below it can produce.
- Keep the same `id` when moving a source into a subfolder of `design/flows/` or renaming it. In `show` and `put`, `targets` lists each directly called definition once with its current name, path and hash. For a broken link, use the call ID and the zero-based `source_field` in `issues`, such as `calls[0].target`.
- Headless MCP can [list, read and compare saved Flows](#mcp-flows "Read saved Flows through MCP"). Only the CLI writes them. Sessions attached to the app cannot read or write them.
- The [design guide for agents](../../skills/stellar-design/SKILL.md "Read a journey, compare a Scenario and change a design safely") explains these steps in order. Headless and attached MCP sessions receive the same text in `instructions` after `initialize`. It gives no permission.
- To give the guide to another agent tool, choose `Stellar → Agent Design Guide…` in the macOS app and pick `~/.claude/skills` or `~/.agents/skills`. The app installs, updates or removes only its own copy that nobody has edited. Earlier copies go to the Trash.

<a id="flow-contract"></a>

#### Describe verification and its handoff

The sign-up Flow above calls PASS. PASS shows a sheet, then checks the response without opening another screen. It returns confirmation to sign-up and can start a receipt Flow under the same parent. Save the following as `pass.yaml` and run `stellar flow-source put . ../pass.yaml` from the project if the file is in its parent directory.

```yaml
format: stellar-flow
schema_version: "1"
id: 0195c530-3acd-7bc1-8414-c213f61cb951
name: PASS
feature: account
entry: 0195c530-3acd-7bc1-8414-c213f61cb971
inputs:
  purpose: {type: Purpose, description: Verification purpose}
outcomes:
  verified: {kind: completion, type: Confirmation}
  expired: {kind: failure, type: Expiry}
handoffs: [0195c530-3acd-7bc1-8414-c213f61cb975]
calls: []
actions:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb971
    name: Request verification
    kind: view
    interaction: sheet
  - id: 0195c530-3acd-7bc1-8414-c213f61cb972
    name: Check response
    kind: system
    interaction: network
    changes: {verification: checked}
routes:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb973
    steps:
      - {action: 0195c530-3acd-7bc1-8414-c213f61cb971}
      - {action: 0195c530-3acd-7bc1-8414-c213f61cb972}
      - {handoff: 0195c530-3acd-7bc1-8414-c213f61cb975}
```

- Use a short `type` name to describe what a person provides or receives. The same failure code must use the same explicit type across Flows. Existing text descriptions in `inputs` and plain `completion` or `failure` values in `outcomes` still work.
- Only `expired` is a direct failure here. Handle `cancelled`, `crash` and failures arriving from nested calls in the caller’s `on` mapping. An older saved `crash` declaration remains readable. Remove it from `outcomes` before saving.
- Optional `interaction` values are `screen`, `sheet`, `dialog` for a View Action and `network`, `local`, `external` for a System Action. The optional `changes` map describes the resulting state. Comparison reports the check in `events` without running it or adding a visible visit.
- `handoffs` lists allowed successor IDs. An empty list permits none. Omit it to use just the successors named in routes. A route selects a successor with a final `handoff` step. Until the receipt Flow exists, `show` reports `missing-target` at both references. The caller still receives the PASS result.

<a id="flow-notice"></a>

#### Edit one notice

`notice` changes the message that one result of one call shows. Give the caller’s ID and its full `result.hash`, then the call ID, the outcome and the new text.

```sh
stellar flow-source notice . 0195c530-3acd-7bc1-8414-c213f61cb952 <hash> \
  0195c530-3acd-7bc1-8414-c213f61cb953 cancelled "Verification stopped. Your name is kept."
```

- Other callers, other results of the same call and the expectations in Scenarios stay as they are.
- The result has the caller’s new `hash`, and `undo_args`: the exact arguments after `stellar` that restore the previous text. Pass them as separate arguments. The undo is refused if the Flow has changed since.
- Empty text leaves the wording undecided. A result without a `notice` shows no message, so the command refuses it. Add the first notice with `put`.

<a id="flow-compare"></a>

#### Compare a Scenario with its path

A Flow can also name its Actions, the routes through them and the Scenarios that record what someone should experience. All four sections, `actions`, `routes`, `scenarios` and `inputs`, are optional. When a Flow has Actions, use their IDs for `entry`, `at` and `to`.

```yaml
actions:
  - {id: 0195c530-3acd-7bc1-8414-c213f61cb960, name: Sign-up form, kind: view}
routes:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb961
    steps: [{action: 0195c530-3acd-7bc1-8414-c213f61cb960}]
scenarios:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb962
    name: Opens the form
    task: Sign up
    route: 0195c530-3acd-7bc1-8414-c213f61cb961
    expected: [{action: 0195c530-3acd-7bc1-8414-c213f61cb960}]
```

```sh
stellar flow-source compare . 0195c530-3acd-7bc1-8414-c213f61cb952 0195c530-3acd-7bc1-8414-c213f61cb962
```

- A route step is an Action, an intermediate `complete`, a call with its `outcome`, or a final `handoff` to another Flow. A call or handoff names the target’s `route` when the target has more than one Action.
- Set `task` on the Scenario to keep the task when the Flow is renamed. If omitted, the comparison uses the Flow name. `task_pointer` identifies the source.
- For a return to the same screen, list its Action again in `expected`. For example, put `retain: [alias]` and `retry: same-call` on the second visit to check that the alias survives and the same call can be retried. Use `retry: none` to expect no retry. Omit it to skip that comparison. Edit expectations only when the intent changes.
- `expected` comes from the Scenario and never changes with the route. `actual` lists every visible Action on the route, including repeated visits. `events` lists calls, handoffs, relayed failures and System Actions. Nothing is executed.
- `status` is `match`, `different`, `undecided` or `unresolved`. Start at `first_difference` for `different` and at `problem` for `unresolved`. An empty expectation or an empty notice is undecided.
- To correct an address in one execution, place `{complete: submitted, value: original}` between the two visits to the address form in the called Flow. Put `outcome: submitted` and `value: corrected` on the call step. Declare `submitted` as a completion and give it an `on` handler on the call. An intermediate completion cannot be the last step.
- On handoff, the original caller receives the first Flow’s completion. Omit `outcome` on the `handoff` step to leave the successor open. To pass a successor completion back, put `outcome: verified` and `forward: verified` on that step and define a handler of that name on the original call.
- An unhandled call failure travels up with its code and optional string `value` intact (`propagation`). After a handoff, the shared parent checks the original call’s handlers. If none matches, the failure stops there (`stopped`).
- Visits start at 0. A visit number filters `expected` and `actual`. The comparison and `branches` cover the entire selected route. `branches` lists only the handlers applied, in order. `sources` gives the file and hash of each Flow on the route.
- Select an actual visit to find each property in its Flow under `selection.properties`. For a form → verification → form route, visit `2` points `notice` to `/calls/0/on/cancelled/notice` after cancellation and `/calls/0/on/expired/notice` after expiry. A first visit without a notice has no such key.
- `entered_by` identifies the call or handoff that started this execution. `returned_from` identifies the original call that supplied the return handler. Use `call_execution` to distinguish retries at the same call site. `selection.state` gives the last observed value and source of each named state per Flow up to this visit, including hidden steps.
- `show` also reports `missing-action`, `missing-call`, `missing-route` and `missing-target` in `issues`, with a JSON pointer in `source_field`.

<a id="flow-overlay"></a>

#### Overlay selected paths for one task

To compare cancellation and expiry during sign-up, pass two Scenario IDs from the same Flow as one comma-separated argument. This example assumes both paths are saved. Select a `visit` only when reading a single Scenario. Headless MCP accepts the same string in the `scenario` field of `document.flow_handoff`.

```sh
stellar flow-source compare . 0195c530-3acd-7bc1-8414-c213f61cb952 0195c530-3acd-7bc1-8414-c213f61cb962,0195c530-3acd-7bc1-8414-c213f61cb965
```

Read each path’s `visits` in order. Each `node` indexes the current response’s `nodes` from zero. A shared form and verification step use the same first two nodes. Returns to the same form through cancellation and expiry use distinct nodes. Do not reuse node numbers across responses.

The overlay uses visible visits from the current Flow. Hidden steps can affect the route without adding screens. A retry kept only in the expectation stays out of the overlay. Duplicate Scenarios, mixed tasks and unresolved routes are refused. Compare an individual Scenario to inspect its `events` and `problem`.

<a id="flow-edit-visit"></a>

#### Choose what to edit at a visit

For a form → verification → form route, the return is visit `2`. Compare it first. Choose a scope from `result.edit.scopes` and set `revision` below to `result.edit.revision`. If the intended scope is unclear, wait for a choice before saving.

```sh
stellar flow-source --help
stellar flow-source compare . "$flow" "$scenario" 2
stellar flow-source edit-visit . "$flow" "$scenario" 2 "$revision" branch-notice "Sign-up verification cancelled."
```

- `branch-notice` updates an existing notice for this call and outcome. All visits using that handler see the change. Other callers, the expiry handler and Scenario expectations stay intact.
- `action-name` renames the shared Action. Selecting the verification screen and renaming it affects both sign-up and recovery when they use that definition.
- Only a resolved actual visit has `edit`. Saving refuses a different visit number or a change in any Flow on the route. Compare again and check the scope.
- Pass each item in `undo_args` to `stellar` as a separate argument to undo. Use the undo result’s `undo_args` to redo. Headless MCP can read the scope and revision. Saving requires the CLI.

#### Flow source compatibility

| Saved data | Read | Write and conversion |
| --- | --- | --- |
| No Flows | Returns an empty list without creating a directory. | The first explicit save creates a definition. |
| `stellar-flow` version 1 | Reads supported fields. | An update must match the saved hash. |
| Unknown version or key | `flow-source` reports the file and reason. | Stops Flow writes and source conversion. |

A document-only save cannot write or delete independent Flow files. If conversion stops, inspect the file using a reader that supports that version.

### `help`

- Writes plain-text help to stdout and exits with 0. When the output changes, update `tools/stellar-cli/tests/fixtures/help.txt` to match. `cargo xtask validate-crate-graph` reads the command list from that file.
- Help lists commands, the roles of stdout and stderr, and an exit code table.
- An extra argument (`stellar help extra`) produces a usage error (64).
- A failure to write to stdout returns 74 (`ioerr`).

### `version`

This command takes no arguments. On success, `result` contains the following fields.

| Key | Value |
|---|---|
| `name` | Package name, currently `"stellar-cli"` (`CARGO_PKG_NAME`) |
| `version` | Package version, currently `"0.0.0"` (`CARGO_PKG_VERSION`) |
| `output_schema_version` | Result envelope schema version, currently `1` |

### `inspect`

`stellar inspect <path>` performs a read-only check of the project root and `stellar.yaml` at the given path.
It calls `stellar_project::probe::probe_project` ([IV.5.1 Project probe](../task-reports/IV.5.1.md "Initial checks for the manifest and Git root")) and skips document chunks such as those under `design/`.

**Arguments**

- Supply exactly one path. Omitting it produces a usage error (64).
- If a single argument starts with `-`, the CLI treats it as an unknown option and exits with 64.
  A lone `-` is a literal path named `-` and does not read stdin.
- Two or more arguments produce the usage error “경로 하나만 받습니다” (only one path allowed, exit code 64).
  For example, `stellar inspect --json demo-project` reports an argument count error before checking the option.

**Inspection order**

1. [Read the path metadata](../../crates/ops/src/snapshot.rs "Handling input paths in inspect"). On failure, the I/O error kind determines the exit code. A missing path produces 66 `no-input`,
   a permission failure produces 77 `no-permission`, and other errors produce `io-error`.
2. [If the path is not a directory](../../crates/ops/src/snapshot.rs "Directory checks and failure responses"), return 1 `not-a-stellar-project` with diagnostic code `not-a-directory`.
3. [Validate the root](../../crates/project/src/root.rs "Checking the project manifest and Git root") with `stellar_project::root::validate_project_root`.
   - The path must contain a regular file named `stellar.yaml`. Otherwise the diagnostic is `missing-manifest`.
   - If `stellar.yaml` exists, inspect `.git`. A directory sets `git_link` to `"directory"` and a file (gitfile) sets it to
     `"gitfile"`. Any other result produces `missing-git`.
   - Check only for the presence of `.git`. The command neither reads its contents nor runs Git.
   - On failure, the exit code is 1 and `error.code` is `not-a-stellar-project`.
4. [Read up to 1 MiB of `stellar.yaml`](../../crates/project/src/probe.rs "Reading the manifest within a size limit") (`MAX_INPUT_BYTES` = 1024 × 1024 bytes).
   - Reject an oversized file before reading the contents. Return 65 `manifest-syntax` with the diagnostic `input-too-large`.
   - Failure to open or read the file returns `manifest-read`. The I/O error kind determines the exit code (77 for permission denied).
   - Non-UTF-8 content returns `manifest-read` with exit code 65 (I/O error kind `InvalidData`).
5. Parse the manifest with the [restricted YAML loader](../../crates/project/src/yaml/loader.rs "Supported YAML syntax and error types"). Failure returns 65 `manifest-syntax`. The diagnostic code is the loader error kind.
   The message format is `<행>행 <열>열: <설명>` (line, column and description). Error kinds include `anchor`, `alias`,
   `custom-tag`, `merge-key`, `non-scalar-key`, `duplicate-key`, `multiple-documents`,
   `empty-document`, `parse`, `input-too-large`, `non-printable`, `nesting-too-deep`,
   and `lookahead-too-large`.
6. [Validate the manifest schema](../../crates/project/src/manifest.rs "Required fields and manifest schema rules"). Failure returns 65 `manifest-schema` with diagnostic code `schema`. The required top-level fields are
   `schema_version`, `project`, `target_profiles` and `dependencies`. Unknown keys are rejected.

**Successful result**

| Key | Value |
|---|---|
| `manifest_schema_version` | The `schema_version` field in `stellar.yaml` |
| `project` | `{"id", "name"}` |
| `git_link` | `"directory"` or `"gitfile"` |
| `target_profiles` | An array of objects with `id`, `platform`, `minimum_os`, `baseline`, `legacy`, `default`, `profile_schema_version`, `registry_version`, `apple_platform`, `api_level`, `ui_system_version` and `capability_set_version`. `legacy` and `default` are booleans. Absent optional fields are `null`. |
| `dependencies` | An array of `{"name", "source", "version"}` objects |

The JSON on stdout omits the input path, each dependency’s `repository` URL and its `library_id`.
The input path appears only in diagnostics on stderr.

## Edit Target Profiles, Context and Bindings

This section covers the commands and inputs from [ADR-0166](../adr/ADR-0166-binding-edit-command-formula-inputs-and-target-profile-writes.md "Binding edits, formula inputs and Target Profile writes").

### Target Profiles (`target-profile`)

```sh
# Lists profiles in saved order. Each entry in the old format adds a legacy-target-profile diagnostic to stderr with recreation advice.
stellar target-profile list ./MyProject
# The first profile must be the default. Values start from the newest registry built into the app.
stellar target-profile add ./MyProject web-modern web baseline=2025 --default
stellar target-profile add ./MyProject phone apple apple_platform=ios minimum_os=26.1
# Changes values only. The kind and registry pin stay the same.
stellar target-profile set ./MyProject phone minimum_os=27
stellar target-profile default ./MyProject phone
stellar target-profile remove ./MyProject web-modern
```

- Keys match `stellar.yaml`: `baseline` and `capability_set_version` for Web, `apple_platform` and `minimum_os` for Apple, and `api_level` and `ui_system_version` for Android.
  Creating an Apple profile requires `apple_platform`.
- Every write command accepts `--dry-run`, which returns the resulting list and `changed` (whether the file would change) without writing.
- `changed` reports whether the meaning of `stellar.yaml` changes. An edit with the same meaning, such as choosing the current default again, returns `false` and writes nothing,
  even if the file is not in canonical form. The MCP proposal gives the same answer.
- A write takes the project save lock, reads `stellar.yaml` again and edits only the Target Profile section. It writes canonical text only if the bytes it read are unchanged.
- `list` and the write commands work only at a Stellar project root (a folder with `stellar.yaml` and `.git`). Elsewhere they fail with `not-a-stellar-project` (exit 1) and write no file.
- Entries in the format before ADR-0159 (`id`, `platform`, `minimum_os` and `baseline` only) lack values that Stellar will not invent, so you cannot change them or make them the default
  (`legacy-target-profile`, exit 1). Run `add … --recreate-legacy` with the same ID and all values to replace the entry in place.
- Rule violations exit with 1: no `--default` on the first profile, removing the default while others remain, or an unknown ID. Invalid keys or values exit with 65. The file stays unchanged on failure.
- MCP offers the same edits as a dry run through `document.propose_target_platforms` (`action`, `id`, `platform`, `fields`, `default`, `recreate_legacy`), only in headless sessions
  (`stellar-mcp` opened without the app). Sessions attached to the app do not have it, and no MCP tool writes profiles yet.

### Expression inputs and Context output

Expression fields in `stellar apply` (Context `default` and `value`, Binding `expression`) accept one of these forms. The root node ID is the StableId of the key, provision or binding that owns the expression.

| Form | Example | Meaning |
|---|---|---|
| `<type> <literal>` | `length 12px`, `color #1e90ff` | One literal in text source syntax |
| `context <key StableId>` | `context 0195…` | Reads one key (provision values only) |
| `formula <expression>` | `formula {token 0195…} * 2` | The canonical expression text used in text sources (ADR-0161) |
| `ast <hex>` | | The older input, still accepted |

- `formula` accepts only the canonical form, with one space on each side of an operator and only the required parentheses. Otherwise it fails with `invalid-transaction` (65) and the character position.
- `default` and `value` in `stellar context` and MCP `document.context` use the same forms. Expressions other than literals and key reads appear as `formula <expression>`, so you can feed the output back in.
  Only expressions from earlier versions with an AST deeper than 64 levels appear as `ast <hex>`.
- Expressions that `canonical` commands add through Context or Binding edits must also be writable as text. An AST deeper than 64 levels is rejected on input, because the next save would fail.
- `stellar apply` does not accept `apply-external-snapshot`, which the app creates from changes to source files on disk (`invalid-transaction`, 65). Use an edit command or change the text source instead.

### Bindings (`create-binding`, `replace-binding`, `delete-binding`)

```json
{"kind":"create-binding","binding":"<new binding StableId>","node":"<node StableId>","property":"0x010a","value_type":"length","expression":"formula {context <key StableId>} + 1px"}
{"kind":"replace-binding","binding":"<binding StableId>","value_type":"length","expression":"length 6px"}
{"kind":"delete-binding","binding":"<binding StableId>"}
```

- `property` and `value_type` use the same syntax as `bindings` in a text source node: a hexadecimal property key and a type name.
- A node property holds one binding, owned by that node. Stellar rejects bundle keys (`bundle-key-reference`), paths with several keys or a trailing index (`binding-target`), types the property does not accept
  (`binding-target-type`), properties that already have a binding (`binding-target-taken`), cycles (`binding-cycle`), and expression type errors or a result type mismatch (`binding-type`).
  A binding ID cannot match any other ID in the document. Token references in the resulting bindings are checked against the types in the project’s token source (`design/tokens/`).
  Tokens from external libraries, tokens from token set files that could not be read, and projects without text sources are not checked yet. Proposals from MCP attached to the app do not recheck token types yet either.
- You cannot create, replace or delete a binding on a locked node or under a locked ancestor. Unlock the node with `set-locked` first.
- `edit-binding` in `canonical` form accepts only create, replace and delete. Restore (tag 4) belongs to undo and fails with `invalid-transaction` (65).
- Undo restores the record as it was before a replace or delete. Exports, `render`, queries and the app canvas use saved binding values. The canvas also evaluates unsaved edits.
- Every export, `render`, value queries and the app canvas use the value of the project token that a binding reads, directly or through a Context value, including aliases. `stellar context --node` and MCP `document.context` resolve tokens and Target Profile environment values the same way.
  A token that is missing, defined twice or part of a cycle has no value. PNG and SVG exports then ask for `--accept-issues` and draw the stored value. Web and native exports fail with `binding-evaluation-failed`, and the canvas draws the stored value.

## Read a trusted project through MCP

`stellar-mcp` can read the saved project structure, document nodes and opt-in component sources inside a project even when the app is closed.
Pass one project root as an absolute path. The current OS user must have registered that folder as trusted.
If several trusted working folders share the same project ID, such as Git worktrees, you can select each root independently.
A relative path returns 64. A missing trust record or a manifest ID that differs from the registered ID returns 77.

When building in the repository, run `cargo build -p stellar-cli -p stellar-mcp` to produce both executables.
If the executable is outside your `PATH`, use `target/debug/stellar-mcp` in the command below.

```sh
stellar-mcp --connection-info --project /path/to/project
```

For the external MCP client’s stdio server configuration, set `command` to the executable path printed by this command.
The output’s `args` array includes the absolute project path and headless mode arguments.

```json
["--headless", "--project", "/path/to/project"]
```

The client sends the following JSON-RPC messages in the same stdio session. Parse `result.contents[0].text` from the response
to request 4 as JSON. Use the desired `documents[].id` in the URI for request 5.

```jsonl
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"resources/list","params":{}}
{"jsonrpc":"2.0","id":3,"method":"resources/templates/list","params":{}}
{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"stellar://project/structure"}}
{"jsonrpc":"2.0","id":5,"method":"resources/read","params":{"uri":"stellar://documents/00000000-0001-7000-8000-000000000001?limit=1"}}
```

These are the key response fields from an isolated trusted project at [commit `bc5b2db2`](https://github.com/taeyoon0137/project-stellar/commit/bc5b2db2a5553f43a8fb7d6812920436a1a29eb8 "Revision used for the MCP response examples").

| Request ID | Response |
|---|---|
| 1 | `protocolVersion = "2025-11-25"`, `capabilities = {"resources":{}}` |
| 2 | `resources[0].uri = "stellar://project/structure"` |
| 3 | `resourceTemplates[0].uriTemplate = "stellar://documents/{document}{?cursor,limit}"` |
| 4 | Body containing `documents[0].id = "00000000-0001-7000-8000-000000000001"` and `revision.generation = 1` |
| 5 | Body containing `offset = 0`, one entry in `items`, `revision.generation = 1` and a `next_cursor` string for the next page |

To read another page, pass the returned `next_cursor` as `cursor` on the same document URI.
A `null` value for `next_cursor` marks the last page. This mode reads only saved data.
It never exposes the current editor selection or unsaved edits.

<a id="flow-changes"></a>

### Review Flow changes

Git status and diffs name the exact place in a Flow that changed. Moving a file, or changing the order of its keys, is not a change.

| Field | Meaning |
| --- | --- |
| `kind` | `add`, `remove` or `change` |
| `caller`, `caller_name` | The Flow that owns the field |
| `call` | The call inside that Flow, or `null` |
| `outcome` | The result, such as `cancelled`, or `null` |
| `property` | The field, such as `notice`, `target` or `scenario.expected` |
| `key` | The screen, input or ID of the action, route or Scenario, or `null` |
| `before`, `after` | The values. `null` means the field was absent |

- `semantic-diff` lists them in `flow_changes`. If a Flow cannot be read, `flow_changes` is `null` and a `flow-changes-unavailable` warning gives the reason.
- `diff-summary` also has `flow_changes`. Its `total` and `by_kind` count document and component changes only. Without `--include-content`, names, outcomes, keys and values are left out.
- `git status` lists them in `semantic.flows` with `area` (`staged` or `unstaged`), without values. They follow the document changes on the same pages. `errors` names each side that could not be read. Document changes stay visible.
- MCP `git.status` returns the same `semantic.flows`. MCP `document.semantic_diff` lists Flow changes after the document changes in `items`, with values, and gives the reason in `flow_error` when a Flow cannot be read.

To stage a Flow, use its source unit from `units`. A single Flow field cannot be staged.

<a id="mcp-flows"></a>

### Read saved Flows

In the same headless session, `document.flow_handoff` reads the files that `stellar flow-source` reads. It never writes, and sessions attached to the app do not have it.

```jsonl
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"limit":100}}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"flow":"0195c530-3acd-7bc1-8414-c213f61cb952"}}}
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"flow":"0195c530-3acd-7bc1-8414-c213f61cb952","scenario":"0195c530-3acd-7bc1-8414-c213f61cb962"}}}
{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"flow":"0195c530-3acd-7bc1-8414-c213f61cb952","scenario":"0195c530-3acd-7bc1-8414-c213f61cb962,0195c530-3acd-7bc1-8414-c213f61cb965"}}}
```

- Without `flow`, `flows` lists the ID, name, path and hash of each Flow. Pass `next_cursor` as `cursor` for the next page. If any Flow in the list changes, start over from the first page.
- With `flow`, the result adds the whole `source`.
- With `flow` and `scenario`, the result is the same [comparison](#flow-compare "Compare a Scenario with its path") as in the CLI. Use `visit` to select a row and inspect its property locations.
- To ask about the same visit again, pass the `sources` of the first comparison as `expected_sources`. If any compared Flow has changed since, the call returns `stale` and lists the affected Flow IDs in `changed`. Compare again without `expected_sources`, because the visit number can now mean another step.
- A source or comparison over 384 KiB returns `too-large`. Read it with the CLI.

### Query project components

`stellar query . components` reads the project’s `design/components/*.stellar.yaml` files in StableId order.
In headless MCP, select `stellar://components` from `resources/list` to read the same entries.
Each `source_hash` is computed from the actual file bytes in the current Git working tree. See [Component source format and query scope](../spec/component-source-v1.md "Component sources and detail query coverage").

```jsonl
{"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":"stellar://components"}}
```

Use the `id` from the list to read a definition. IDs distinguish definitions with the same name.
For a placed instance, the component reference property (`0x0a01`) in `query node` holds this ID.

```sh
stellar query . component 0195c530-3acd-7bc1-8414-c213f61cb965
```

```jsonl
{"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"stellar://components/0195c530-3acd-7bc1-8414-c213f61cb965?limit=100"}}
```

Both interfaces return `nodes` starting at the root, with parents before children and siblings in display order.
Each node has `id`, `parent` (null for the root), `order_key`, `display_name`, `kind`, `visible`, `locked`, `payload` and `bindings`.
`kind` is `frame`, `fragment`, `rectangle`, `ellipse`, `line`, `polygon`, `path`, `text`, `image` or `component-instance`. The `payload` fields depend on it.
In a Frame, `width` and `height` are plain numbers in logical pixels. Other kinds use the source notation with a unit, such as `120px`. The last two of the six numbers in a Frame’s `transform` give the position in the parent’s coordinate system.
Fills, borders, corners and clipping retain their source values. A nested instance lists its overrides without expanding its definition.
`bindings` lists the formulas stored on the node, or is `null`. `payload` keeps the stored values and does not apply those formulas.
The CLI returns a complete definition. To page through headless MCP results, use the returned `next_cursor` as `cursor` on the same URI.
If the project revision or the selected file’s `source_hash` changes, start over from the first page.

<a id="component-uses"></a>

### Find where a component is used

Before you change a component, list the places that use it.

```sh
stellar query . component-uses 0195c530-3acd-7bc1-8414-c213f61cb965
```

```jsonl
{"jsonrpc":"2.0","id":8,"method":"resources/read","params":{"uri":"stellar://component-uses/0195c530-3acd-7bc1-8414-c213f61cb965?limit=100"}}
```

`entries` lists the definition, then its public properties, then every instance placed directly in a document or in another component.

| `kind` | Fields |
|---|---|
| `definition` | `name` and the root `node` |
| `public-property` | `property` ID and its saved `declaration` |
| `instance` | `node`, the `document` or `owner_component` that holds it, and `overrides` |

- `file` and `line` give the place in `design/`. `line` is text.
- An override that no longer fits has a `diagnostic`: `unknown-property`, `private-property`, `value-type-mismatch` or `nested-access`. It stays in the list so you can fix it.
- For example, if a public property of Badge becomes private, query the Badge ID. If an instance in Card overrides it, the result shows `private-property` and the instance’s `owner_component`, `file` and `line`. Correct that override and validate the source again. This diagnostic read does not authorize saving or exporting an invalid project.
- Instances created by expanding another component are not listed.
- The query needs text sources that match the saved project. If the local cache is newer than the sources, the query is refused.
- The CLI returns every entry. MCP returns pages, and only in a headless session.

<a id="preview-variant"></a>

### Check a View Variant

Read one element as a saved View shows it, then export the same Variant.

```sh
stellar query . preview DOCUMENT_UUID VIEW_UUID NODE_UUID --variant VARIANT_UUID
stellar render . DOCUMENT_UUID VIEW_UUID --variant VARIANT_UUID --output /tmp/variant.png
stellar export web . DOCUMENT_UUID VIEW_UUID --frame FRAME_UUID --variant VARIANT_UUID
```

- The result has `visible`, `paint_order` (a higher number is drawn later) and `bounds` as left, top, right and bottom in View coordinates, before clipping. Without `--variant` it describes the base View.
- The equality conditions of the Variant choose the variables. Other variables keep their defaults. Every Variant that then matches applies, and `matched_variants` lists them.
- If equally specific Variants set the same item to different values, or the ID is not in the View, the command fails.
- `issues` lists values that the screen could not show. An export with such values needs `--accept-issues`.
- For a text node, `text` and `line_count` report the resolved content and line count. PNG and SVG use the preview’s fonts and line layout. SVG stores glyph outlines as paths.
- `web`, `styles`, `swiftui`, `appkit` and `compose` also accept `--variant`. They export one static state. Selecting a subtree with `--frame` preserves inherited visibility, including hiding from the Slot host and its ancestors in the component definition. A target that cannot represent a hidden root returns a diagnostic.
- In headless MCP, call `document.export_web_frame` with `{"document":"DOCUMENT_UUID","view":"VIEW_UUID","frame":"FRAME_UUID","variant":"VARIANT_UUID"}`. Omit `frame` for the entire View. HTML rejects unsupported Text nodes. Compare text and line breaks in the PNG.
- `query preview` reads saved files only. MCP has no equivalent yet.
- In a headless MCP session, `document.export_png` accepts the same Variant ID as `variant` and follows the same rules. The result repeats it, or has `null` for the base View.

### Read diagnostics for saved documents

The current headless server advertises `resources` and `tools` during `initialize`.
The `document.validate` tool in `tools/list` uses the same validator as `stellar validate`.
Omit `document` to check the entire project for this session or specify a document to check it alone.

```jsonl
{"jsonrpc":"2.0","id":6,"method":"tools/list","params":{}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"document.validate","arguments":{"document":"00000000-0001-7000-8000-000000000001","limit":100}}}
```

Parse `result.content[0].text` as JSON. The `valid`, `errors` and `warnings` fields cover the entire check.
Each entry in `items` gives a document ID, severity, diagnostic code and message for the current page.
Unresolved references are warnings. If `next_cursor` is a string, pass it as `arguments.cursor` in the next call for the same target.
The page size defaults to 200 entries, with a maximum of 1,000 entries and a JSON size limit of 393,216 bytes (384 KiB).
Older cursors are rejected after a save or when a new check finds different results. Start over from the first page.

### Compare Git HEAD with saved documents

In the same headless session, `document.semantic_diff` compares the current branch’s committed HEAD with the saved documents on disk and the shared definitions in `design/components/`, matching by StableId.
Omit the arguments or set `base` to `HEAD`.

```jsonl
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"document.semantic_diff","arguments":{"base":"HEAD","limit":100}}}
```

In `result.content[0].text`, `base_commit` identifies the pinned HEAD commit, `revision` gives the current storage generation and
`component_source_hash` is the hash of the project’s current set of component files.
Each entry in `items` gives the target object, property path and before and after values or move positions.
For a shared component change, `component` holds the definition ID and `document` is `null`.
Pass `next_cursor` to the same tool as `arguments.cursor` for the next page. If the commit, storage generation or component files change, start over from the first page.
Both sides must have the same project ID. HEAD must contain the committed text source under `design/`, or `design/current` in commits made before the text source.
The working folder also needs its local cache. After a fresh clone, run `stellar cache rebuild <project>` first. At HEAD, the tool opens only definitions committed as regular files and rejects Git symlinks that would require resolving a target.

## Export fixed Frames from a View as HTML and CSS

```sh
# Get the saved document and View IDs from documents[].pages[].views[] in the query result.
stellar query /path/to/project project

stellar export-web /path/to/project DOCUMENT_UUID VIEW_UUID > /tmp/view-result.json
# Extract the HTML only if the exit code is 0.
jq -jer '.result.html' /tmp/view-result.json > /tmp/view.html
```

The command exports the selected View in a saved document as a standalone HTML file with embedded CSS.
For fixed-size Free Frames and Fragments, it projects dimensions, affine transforms, color spaces and RGBA values, solid borders, per-corner radii and clipping.
It omits the root’s canvas translation and adjusts child coordinates for the parent’s border. It flattens Fragments while preserving visibility and OrderKey paint order.
Rectangle Shapes use the same CSS for dimensions, per-corner radii and supported modifiers. The modifier sequence may contain zero or more active Transforms followed by at most one solid Fill.
Placed Free Frame component instances expand from their definitions in `design/components/`.
Overrides of the public properties declared in `design/interfaces/` are applied. `render` draws the same values.
Save first and specify the document and View IDs. Export does not read the unsaved active document or the app’s active window.

Unsupported input returns a diagnostic with the node ID, exit code 1 and `html: null`. This includes Text, layout references, Frame modifiers, other Rectangle modifiers (including Stroke),
Ellipse, Line, Polygon, Path, Image, path clips, unresolvable records or profiles and values outside the supported numeric range.
The export preserves color declarations and separately warns about browser compositing of partially transparent colors.
The value of `result.format` is `fixed-free-frame-html` or `css-layout-html`. See the [specification](../spec/web-frame-export.md "Output and errors for fixed Frame export") for other output and error contracts.
For images and file output, see [Render images and export files](#render-images-and-export-files "Image output commands and options").

Browser appearance has no automated check. Follow the manual verification procedure in the specification.

## Render images and export files

This section covers the implementation described in [ADR-0142 on rendering and export](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md#decision "Rendering commands and generated output policies"). See `tools/stellar-cli/src/{render,export,export_png,export_svg}.rs` and
`crates/ops/src/{export_view,export_svg,export_files}.rs`.

```sh
# Render a saved View as SVG. The extension determines the format. Text is written only as outline Paths.
stellar render /path/to/project DOCUMENT_UUID VIEW_UUID --output /tmp/view.svg --scale 2
# Render the same View as PNG. The export png command fixes the format.
stellar export png /path/to/project DOCUMENT_UUID VIEW_UUID --output /tmp/view.png --profile display-p3
# Write generated code to files. Existing user files in the output directory prevent all writes.
stellar export swiftui /path/to/project DOCUMENT_UUID VIEW_UUID --out-dir /tmp/ios-view
```

- The `export` subcommands are `png`, `svg`, `web`, `styles`, `swiftui`, `appkit` and `compose`.
  The `export png|svg` commands use the same argument parser and ops function as `render --format png|svg`.
  The `export web` and `export styles` commands use the same paths as `export-web` and `export-styles` respectively. Both older names still work.
- PNG and SVG share `stellar_ops::export_view::prepare_view` for preparation. It uses the app’s scene conversion, fixes the inputs and runs preflight diagnostics.
  PNG renders to a CPU target. SVG uses the export crate’s SVG writer. Both output formats use atomic writes by renaming a temporary file in the same directory.
  Identical saved generations and options produce identical bytes. `render_writes_the_golden_svg_and_png` in `tools/stellar-cli/src/render/tests.rs` compares both formats with golden files.
- Skipped nodes, such as text with unavailable fonts, cause failure unless you pass `--omit-skipped`.
  Preflight issues that require review cause failure unless you pass `--accept-issues`. Error codes differ only by the format prefix, as in `png-skipped-nodes` and `svg-skipped-nodes`.
- The headless tool lacks a rasterizer for raster boundaries. A View with shadows, blur or a blend mode other than Normal fails with `png-unsupported` for PNG or `svg-rejected` for SVG.
  The tool writes no file and never approximates or silently omits these effects.
- `--variant VARIANT_UUID` draws the View with one saved Variant. See [Check a View Variant](#preview-variant "Read an element and export a saved Variant").
- The `--profile` option sets the PNG color profile (srgb or display-p3). Passing it for SVG produces a usage error.
- For untrusted projects, a separate worker process (`stellar-parser-worker`) decodes PNG image assets first by default ([ADR-0160 on parser isolation](../adr/ADR-0160-parser-isolation-call-sites-and-trust-default.md#decision "Image decoding in untrusted projects")).
  The CLI searches for the worker next to `stellar`. Set the `STELLAR_PARSER_WORKER` environment variable to an absolute path to override the location.
  If the worker is missing, crashes, times out or exceeds the memory limit without returning a result, the CLI returns `png-rejected` or `svg-rejected` (exit 1) and writes no file.
  For a missing worker, timeout or memory limit, the message suggests a remedy based on the current settings.
  The `STELLAR_PARSER_ISOLATION` values are `auto` (the default, which permits in-process decoding only for trusted projects), `worker` and `in-process`.
  Other values fall back to `worker`.
- The worker’s memory limit for validation derives from the PNG decoding limits. Images within those limits, including 16-bit RGBA images up to 8192×8192, fit within the worker’s memory limit.
- In an unoptimized (debug) build, validating a boundary-size image (8192×8192 16-bit RGBA) can exceed the 10-second limit and fail with `png-rejected`.
  With a debug `stellar`, set `STELLAR_PARSER_WORKER` to the absolute path of a release worker (`target/release/stellar-parser-worker`, built with `cargo build --release -p stellar-parser-worker`).
  A release `stellar` uses the release worker next to it.
- Without `--out-dir`, `web|styles|swiftui|appkit|compose` return generated output in JSON as before.
  With `--out-dir`, they write the same output to generated files (`index.html`, `styles.js`, `StellarView.swift`, `stellar/generated/StellarView.kt`).
  The `export styles --out-dir` command accepts only `--target react-native`. The `index.html` file from `export web` includes the web CSS.

## Output contract

`tools/stellar-cli/src/output.rs` defines the output contract. The JSON Schema is in
`tools/stellar-cli/schema/cli-result.v1.schema.json`.

### stdout and stderr

- **stdout** contains exactly one JSON result envelope followed by one newline whenever a command runs,
  whether it succeeds or fails. Help is the only exception.
- **JSON formatting** is deterministic. The writer omits extra whitespace and escapes newlines in strings,
  so each result fits on a single line.
- **Usage errors (64)** occur before the command runs. stdout stays empty. stderr contains a message and
  the hint `` `stellar --help`로 사용법을 확인하세요. ``.
- **stderr** carries human-readable diagnostics and may include local details such as the input path.
  Its format is outside the contract. The current forms are listed below.
  - Failure — `stellar <command>: 오류(<error.code>): <error.message> [<input path>]`
  - One line per diagnostic — `stellar <command>: <severity>(<code>): <message>`
  - Usage error — `stellar: <message>` with the hint on the next line
- **Schema identifier** — `stellar-cli/result` is independent of the executable name. It remained the same
  when [XXIV.4.1 Executable name](../task-reports/XXIV.4.1.md "Why the executable is named stellar") set the executable name to `stellar`.

### Envelope v1

Every key always appears in the order below. The schema rejects extra keys (`additionalProperties: false`).

| Key | Value |
|---|---|
| `schema` | `"stellar-cli/result"` |
| `schema_version` | `1`. Increases only for incompatible changes |
| `command` | Canonical command name (`"version"`, `"inspect"`), even when invoked through an alias |
| `ok` | `true` on success |
| `exit_code` | Process exit code |
| `exit_name` | Stable name of the exit code (see the table below) |
| `result` | Command-specific result object. On failure it is `null`, unless the command returns evidence for its verdict, such as `validate`, `ci`, `semantic-merge` or `export-web` |
| `error` | `{"code", "message"}`, or `null` on success |
| `diagnostics` | Array of `{"severity", "code", "message"}` objects. May be empty |

- `severity` is one of `"error"`, `"warning"` or `"info"`.
- `error.code` and `diagnostics[].code` are stable kebab-case codes. The human-readable `message`
  does not contain the input path. It can name a file inside the project, such as a text source file with its line and column.
  A file system error while recovering an interrupted save can include the full path of the file.
- A `result` can contain the output location you passed (`path`, `out_dir`) and the file names a command reports, some of them
  as absolute paths. Check it before sharing.
- Successful `version` and `inspect` commands currently produce no diagnostics. `inspect --structure` can report problems found while opening the project.

## Exit codes

Code 0 indicates success and 1 a domain failure. Codes 64 and above use the values from BSD `sysexits.h`
(`tools/stellar-cli/src/exit.rs`). External scripts and CI rely on this public contract. Never change a value
or reuse it for another purpose.

| Code | `exit_name` | Help description | When current commands return it |
|---|---|---|---|
| 0 | `ok` | Success | The command succeeded. `diagnose` returns 0 even when it reports diagnostics |
| 1 | `failure` | Domain failure, such as a validation diagnostic | The command ran, but the verdict or requested change failed: not a Stellar project root, validation errors, merge conflicts, failed `ci`, a rejected `apply`, or an export or render that could not be completed |
| 64 | `usage` | Usage error | Missing command, unknown command or option, wrong argument count or format, or a non-UTF-8 argument |
| 65 | `dataerr` | Invalid input data format | Invalid input content, such as `apply` JSON, CSS declarations or `component-source` values, unreadable or inconsistent project data, base revision mismatch, another write during `apply`, an invalid or stale cursor in `query tree`, or a stale cursor in `diagnose` |
| 66 | `noinput` | Missing or unreadable input | The path, saved project, document, View, node or component does not exist |
| 69 | `unavailable` | Required functionality unavailable | Git or a library is unavailable, another save is in progress when the project is opened, the text source cannot represent the project, `merge-driver` does not support the file, or `diagnostics` cannot find the user data folder |
| 70 | `software` | Internal error | Internal processing failure, such as a projection, merge or PNG render error. The executable also falls back to this value when converting an out-of-range code to an exit byte |
| 73 | `cantcreat` | Cannot create output | The output or project could not be created or saved, including I/O errors of kind `AlreadyExists` |
| 74 | `ioerr` | I/O error | Failed write to stdout or another I/O error |
| 75 | `tempfail` | Temporary failure, retry allowed | Save lock busy, text source or Git index changed during the command, library fetch failed, stale `git status` cursor, full `diagnostics` queue, or an I/O error of kind `Interrupted`, `WouldBlock` or `TimedOut` |
| 76 | `protocol` | Protocol error | Currently unused |
| 77 | `noperm` | Insufficient permissions | No permission to access a file, the project is not trusted, or `diagnostics enqueue` has no consent |
| 78 | `config` | Configuration error | The user data folder for save locks, the Git identity or the library cache is not available |

`ExitStatus::from_io_kind` maps I/O errors to exit codes as follows.

| `std::io::ErrorKind` | Exit code |
|---|---|
| `NotFound` | 66 |
| `PermissionDenied` | 77 |
| `AlreadyExists` | 73 |
| `Interrupted`, `WouldBlock`, `TimedOut` | 75 |
| `InvalidData` | 65 |
| Other | 74 |

## inspect errors

| Condition | Exit code | `error.code` | `diagnostics[].code` |
|---|---|---|---|
| Path does not exist | 66 | `no-input` | None |
| Permission denied for the path | 77 | `no-permission` | None |
| Other I/O error reading path metadata | Depends on I/O error kind | `io-error` | None |
| Path is not a directory | 1 | `not-a-stellar-project` | `not-a-directory` |
| Missing `stellar.yaml` | 1 | `not-a-stellar-project` | `missing-manifest` |
| Missing `.git` | 1 | `not-a-stellar-project` | `missing-git` |
| Cannot open or read `stellar.yaml` | Depends on I/O error kind | `manifest-read` | None |
| `stellar.yaml` is not UTF-8 | 65 | `manifest-read` | None |
| `stellar.yaml` exceeds 1 MiB | 65 | `manifest-syntax` | `input-too-large` |
| Invalid or disallowed YAML syntax | 65 | `manifest-syntax` | Loader error kind, such as `anchor` |
| Schema error | 65 | `manifest-schema` | `schema` |

## Examples

The following output was captured on macOS at [commit `993d7d0`](https://github.com/taeyoon0137/project-stellar/commit/993d7d0603b6ce857fec9d0032295dfe247bf95a "Revision used for the inspect examples"). Commands shown as `$ stellar ...` ran as
`cargo run -q --manifest-path <repo>/Cargo.toml -p stellar-cli -- ...`. The labels `[stdout]`, `[stderr]`
and `[exit]` identify standard output, standard error and the exit code.

### Prepare a sample project

```sh
mkdir -p cli-demo/demo-project && cd cli-demo
(cd demo-project && git init -q)
cat > demo-project/stellar.yaml <<'EOF'
schema_version: 1
project:
  id: 0195c530-3acd-7bc1-8414-c213f61cb965
  name: Demo Project
target_profiles:
  - id: apple-desktop
    platform: apple
    minimum_os: "26.0"
dependencies: {}
EOF
```

`inspect` checks only for the presence of `.git`, so the failure examples used directories created
with `mkdir -p <directory>/.git`.

### `version`

```text
$ stellar version
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"version","ok":true,"exit_code":0,"exit_name":"ok","result":{"name":"stellar-cli","version":"0.0.0","output_schema_version":1},"error":null,"diagnostics":[]}
[stderr]
[exit] 0
```

`stellar -V` produced the same result.

### Successful `inspect`

```text
$ stellar inspect demo-project
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":true,"exit_code":0,"exit_name":"ok","result":{"manifest_schema_version":1,"project":{"id":"0195c530-3acd-7bc1-8414-c213f61cb965","name":"Demo Project"},"git_link":"directory","target_profiles":[{"id":"apple-desktop","platform":"apple","minimum_os":"26.0","baseline":null}],"dependencies":[]},"error":null,"diagnostics":[]}
[stderr]
[exit] 0
```

The SHA-256 hashes of files under `demo-project` and the output of `ls -laR` were identical before and after the command.

This manifest declares a dependency. The `with-dep/stellar.yaml` file contains
`repository: https://example.com/design-system.git` and `library_id`. The command omits both from its output.

```yaml
schema_version: 1
project:
  id: 0195c530-3acd-7bc1-8414-c213f61cb965
  name: Demo Project
target_profiles:
  - id: web-modern
    platform: web
    baseline: modern
dependencies:
  design-system:
    source: git
    library_id: 0195c530-3acd-7bc1-8414-c213f61cb966
    repository: https://example.com/design-system.git
    version: v2.4.0
```

```text
$ stellar inspect with-dep | jq .
{
  "schema": "stellar-cli/result",
  "schema_version": 1,
  "command": "inspect",
  "ok": true,
  "exit_code": 0,
  "exit_name": "ok",
  "result": {
    "manifest_schema_version": 1,
    "project": {
      "id": "0195c530-3acd-7bc1-8414-c213f61cb965",
      "name": "Demo Project"
    },
    "git_link": "directory",
    "target_profiles": [
      {
        "id": "web-modern",
        "platform": "web",
        "minimum_os": null,
        "baseline": "modern"
      }
    ],
    "dependencies": [
      {
        "name": "design-system",
        "source": "git",
        "version": "v2.4.0"
      }
    ]
  },
  "error": null,
  "diagnostics": []
}
```

In this project, `.git` is a gitfile containing the single line `gitdir: ../demo-project/.git`.

```text
$ stellar inspect gitfile-project | jq -r .result.git_link
gitfile
```

### `inspect` domain failures (1)

```text
$ stellar inspect plain-dir
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":1,"exit_name":"failure","result":null,"error":{"code":"not-a-stellar-project","message":"Stellar 프로젝트 root가 아닙니다"},"diagnostics":[{"severity":"error","code":"missing-manifest","message":"같은 경로에 stellar.yaml이 없습니다"}]}
[stderr]
stellar inspect: 오류(not-a-stellar-project): Stellar 프로젝트 root가 아닙니다 [plain-dir]
stellar inspect: error(missing-manifest): 같은 경로에 stellar.yaml이 없습니다
[exit] 1
```

```text
$ stellar inspect no-git
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":1,"exit_name":"failure","result":null,"error":{"code":"not-a-stellar-project","message":"Stellar 프로젝트 root가 아닙니다"},"diagnostics":[{"severity":"error","code":"missing-git","message":"같은 경로에 .git(디렉터리 또는 gitfile)이 없습니다"}]}
[stderr]
stellar inspect: 오류(not-a-stellar-project): Stellar 프로젝트 root가 아닙니다 [no-git]
stellar inspect: error(missing-git): 같은 경로에 .git(디렉터리 또는 gitfile)이 없습니다
[exit] 1
```

```text
$ stellar inspect demo-project/stellar.yaml
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":1,"exit_name":"failure","result":null,"error":{"code":"not-a-stellar-project","message":"Stellar 프로젝트 root가 아닙니다"},"diagnostics":[{"severity":"error","code":"not-a-directory","message":"입력 경로가 디렉터리가 아닙니다"}]}
[stderr]
stellar inspect: 오류(not-a-stellar-project): Stellar 프로젝트 root가 아닙니다 [demo-project/stellar.yaml]
stellar inspect: error(not-a-directory): 입력 경로가 디렉터리가 아닙니다
[exit] 1
```

### `inspect` input errors (65, 66)

`broken-yaml/stellar.yaml` has two lines using an anchor and an alias (`schema_version: &a 1` and `project: *a`).

```text
$ stellar inspect broken-yaml
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":65,"exit_name":"dataerr","result":null,"error":{"code":"manifest-syntax","message":"stellar.yaml YAML 문법 오류"},"diagnostics":[{"severity":"error","code":"anchor","message":"1행 19열: anchor는 허용되지 않습니다"}]}
[stderr]
stellar inspect: 오류(manifest-syntax): stellar.yaml YAML 문법 오류 [broken-yaml]
stellar inspect: error(anchor): 1행 19열: anchor는 허용되지 않습니다
[exit] 65
```

`bad-schema/stellar.yaml` adds the top-level key `extra: 1` to an otherwise valid manifest.

```text
$ stellar inspect bad-schema
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":65,"exit_name":"dataerr","result":null,"error":{"code":"manifest-schema","message":"stellar.yaml 스키마 오류"},"diagnostics":[{"severity":"error","code":"schema","message":"알 수 없는 키: <root>.extra"}]}
[stderr]
stellar inspect: 오류(manifest-schema): stellar.yaml 스키마 오류 [bad-schema]
stellar inspect: error(schema): 알 수 없는 키: <root>.extra
[exit] 65
```

```text
$ stellar inspect does-not-exist
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":66,"exit_name":"noinput","result":null,"error":{"code":"no-input","message":"입력 경로가 없습니다"},"diagnostics":[]}
[stderr]
stellar inspect: 오류(no-input): 입력 경로가 없습니다 [does-not-exist]
[exit] 66
```

`stellar inspect -` also returned 66 because the path `-` did not exist. The stderr message ended in `[-]`.

### Usage errors (64)

Usage errors leave stdout empty.

```text
$ stellar inspect
[stdout]
[stderr]
stellar: inspect: inspect에는 프로젝트 경로가 필요합니다
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar inspect --json
[stdout]
[stderr]
stellar: inspect: 알 수 없는 옵션: --json
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar inspect --json demo-project
[stdout]
[stderr]
stellar: inspect: inspect는 경로 하나만 받습니다: demo-project
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar version extra
[stdout]
[stderr]
stellar: version: version은 인자를 받지 않습니다: extra
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar frobnicate
[stdout]
[stderr]
stellar: 알 수 없는 명령: frobnicate
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar
[stdout]
[stderr]
stellar: 명령이 필요합니다.
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

## Scripting

- Check the exit code first. If it is 64, stdout is empty. Skip JSON parsing.
- For other exit codes, stdout contains a single-line envelope and `exit_code` matches the process exit code.
- Branch on `error.code` and `diagnostics[].code`. The `message` field is for human readers, and the stderr
  format is outside the contract.
- To capture only stdout, discard stderr. The following examples show recorded output.

```text
$ stellar inspect demo-project | jq -c .result.project
{"id":"0195c530-3acd-7bc1-8414-c213f61cb965","name":"Demo Project"}

$ stellar inspect plain-dir 2>/dev/null | jq -r '.exit_name, .error.code, .diagnostics[0].code'
failure
not-a-stellar-project
missing-manifest
```

## Planned scope of ADR-0005 Layer 1

This section covers [ADR-0005 §1 Layers](../adr/ADR-0005-agent-tool-layers.md#1-3계층-구조와-의존-방향 "The three layers and their dependency rules"), [§2 CLI](../adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Standalone command behavior and exit codes"), [§7 Distribution](../adr/ADR-0005-agent-tool-layers.md#7-배포와-명령줄-설치 "Distribution and installation consent"), [§8 Crate layout](../adr/ADR-0005-agent-tool-layers.md#8-crate-배치 "Crates and allowed dependencies for each tool"), and [Phase XXIV of the implementation plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "Implementation tasks for the headless CLI and Git driver"). See the command table above for the current
query, validation, apply and CI commands. Installation has a separate scope. Individual WBS tasks define
implementation details and numeric limits ([ADR-0005 §9 Implementation decisions](../adr/ADR-0005-agent-tool-layers.md#9-구현-세부-결정-원칙 "When implementation details and limits are set")).

### Layer boundaries

- L1 (`stellar`, `stellar-ops`) has no AI, MCP, model or agent commands or dependencies. L2
  (`stellar-mcp`) calls the L1 library in process. Lower layers have no knowledge of higher layers.
- `stellar` works directly on project files, the source of truth. CI and the merge driver must work without
  the app, so the running app is just one of several writers. The CLI runs independently of it.
- [XXIV.4.7 on dependency checks](../task-reports/XXIV.4.7.md "Inventory of commands and transitive dependencies") adds an inventory check to `cargo xtask validate-crate-graph` to ensure that `stellar` has no AI, MCP, model or agent commands
  and no direct or transitive dependencies on the corresponding crates.

### Command roadmap and scope

| Command | Plan | WBS |
|---|---|---|
| `validate`, `semantic-diff`, `semantic-merge`, `migrate` | Previously planned commands | [XXIV.1.3 Validation and merge](../task-reports/XXIV.1.3.md "Validation, comparison, merge and migration commands") |
| `render`/`export` | [Render images and export files](#render-images-and-export-files "Supported export commands and limitations") are implemented. Rasterization at raster boundaries and headless Text layout remain pending | [XXIV.1.4 Render and export](../task-reports/XXIV.1.4.md "Rendering and file export commands") |
| Extended `inspect`, `query` | Return the project structure, document tree with cursor-based pagination, node properties, tokens and components as JSON with the revision. Keep existing `inspect` fields compatible and leave files unchanged | [XXIV.4.3 Project queries](../task-reports/XXIV.4.3.md "Querying project structure and node properties") |
| `apply` | Read CommandTransaction JSON and a base revision from a file or stdin. Validate against a closed enum and write atomically by switching generations. Record the headless CLI as the writer in generation metadata. `--dry-run` outputs only a semantic diff | [XXIV.4.4 Applying edits](../task-reports/XXIV.4.4.md "Validating, saving and previewing edit requests") |
| Git merge driver mode | Accept paths for base, ours, theirs and the result. Run semantic merge noninteractively. Preserve originals and exit with a nonzero code on unresolved semantic conflicts. Register the driver in `.gitattributes` and Git config only through a user-approved command. Never change global config automatically | [XXIV.2.1–XXIV.2.3 Git merge driver](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv2-git-custom-driver "Noninteractive merges, conflicts and registration") |
| CI mode | Check lockfile resolution, validate the project and check whether migration is required. Redact project text, names and paths from the semantic diff summary artifact by default. Provide a performance replay CLI | [XXIV.3.1–XXIV.3.3 CI tools](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv3-ci-도구 "CI validation, redaction and performance replay") |

The output policy remains unchanged. stdout carries only JSON results and stderr carries only diagnostics.

### Crate structure

- `stellar-ops` is the shared headless library. `stellar-cli` depends on it directly. For `export-web`,
  the fixed Frame projection to HTML and CSS reuses codegen, accessibility and target-profile in ops ([ADR-0049 on code generation](../adr/ADR-0049-codegen-crate.md#decision "One-way code generation and the shared intermediate representation")).
  Dependencies on local-ipc, agent-protocol, mcp-core, agent-host and ffi remain prohibited.
- [ADR-0020 on external dependencies](../adr/ADR-0020-agent-tool-dependencies.md "Approved dependencies for JSON input and output") approved `serde` and `serde_json` for `stellar` JSON I/O. Planned adoption tasks include [XXIV.4.3 Project queries](../task-reports/XXIV.4.3.md "Querying project structure and node properties")
  and [XXIV.4.4 Applying edits](../task-reports/XXIV.4.4.md "Validating, saving and previewing edit requests"). The current internal JSON module (`src/json.rs`) uses no external crates. Keep its body
  identical to `crates/mcp-core/src/json.rs` when you change either file.

### Writing while the app is running

- `stellar apply` and Save Now in the app window share a lock per project ID and canonical target for
  the same OS user. When the lock is busy, the CLI returns `save-lock-busy` (75) and the app reports a
  save failure while preserving unsaved edits. Both check the current generation under the lock before
  writing. CLI dry runs and app saves without changes require no lock. The lockfile lives in the OS user's
  data directory outside the project and Git ([XXIV.4.5 Write lock](../task-reports/XXIV.4.5.md "Cross-process save locking")).
- Recording the writer kind in generation metadata remains pending under [XXIV.4.4 Applying edits](../task-reports/XXIV.4.4.md "Validating, saving and previewing edit requests").
- Merge driver mode writes merge results only to the temporary path supplied by Git and conflict records only under `.stellar/merge/`, so save locks and checks for a running app do not apply.
- L1 can write while the app has the same project open. If the CLI saves first, an app still on the old generation
  gets a stale-generation failure when saving. Semantic reconciliation of external generations is follow-up work for [XXIV.4.6 External changes](../task-reports/XXIV.4.6.md "Reconciling CLI saves with the open app").
- If a change overlaps an agent lease, the agent session ends without automatic rollback. L1 writes receive no
  agent attribution.

### Planned exit code meanings

The exit codes and names follow [XXIV.1.2 Exit codes](../task-reports/XXIV.1.2.md "Exit codes and the JSON output contract"). The draft of [ADR-0005 §2 CLI](../adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Initial proposal for command exit codes")
proposed the following meanings. Current commands already return every code in this table except 76. See [Exit codes](#exit-codes "When current commands return each code") for when they do.

| Code | Planned meaning |
|---|---|
| 1 | Validation diagnostics, unresolved semantic conflict or rejected command |
| 65 | Input schema error or base revision mismatch |
| 66 | Cannot find or open the project |
| 69 | A Stellar component required for the requested operation is unavailable |
| 73 | Save failed |
| 75 | Save lock busy |
| 76 | Internal protocol version mismatch |

The Git merge driver documentation must state that every nonzero exit code counts as a conflict.
Codes 128 and above are reserved for signals.

### Distribution and installation

The [initial macOS app requirements](../roadmap/acceptance.md#policy "In-app sessions and external calls") also include the `stellar-mcp` bridge, in-app agent sessions and task skills. [Candidate build verification](../roadmap/acceptance.md#release-gap "Why the earlier exclusion check needs to change") is pending. The standalone CLI distribution below has separate requirements.

- Bundle `stellar` as a helper in the macOS app. Sign and notarize the helper and app according to Apple's
  official code signing and notarization documentation. Give the helper none of the app's entitlements ([XXIV.5.1 App bundle](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv5-macos-번들-배포와-stellar-명령-설치 "Signing and notarizing the bundled CLI")).
- Provide a standalone signed and notarized `stellar` distribution for headless macOS and CI machines
  without the app. Exclude `stellar-mcp` ([XXIV.5.2 Standalone distribution](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv5-macos-번들-배포와-stellar-명령-설치 "Distributing the macOS command without the app")).
- At first launch, offer to install the command on the user's shell PATH. Do not create or change any
  files for installation until the user explicitly agrees ([XXIV.5.3–XXIV.5.6 CLI installation](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv5-macos-번들-배포와-stellar-명령-설치 "Installation paths, user consent, setup and removal")).
- The default name is `stellar`. If PATH resolves `stellar` first to another program instead of Stellar's own
  symlink, preserve the existing file and install as `stellar-cli`. If that name is also in use, skip
  installation and notify the user.
- Keep installation status only in the app's user preferences (OS user data). Exclude it from the project,
  Git and telemetry.
- Windows distribution is deferred under [ADR-0006 on deferred Windows support](../adr/ADR-0006-windows-support-deferred.md "Reasons for deferring Windows distribution").

## Related code and documents

- `tools/stellar-cli/src/cli.rs` — command registry, help, argument parsing and output dispatch
- `tools/stellar-cli/src/commands.rs` — implementations of `version` and `inspect`
- `tools/stellar-cli/src/output.rs` — envelope and roles of stdout and stderr
- `tools/stellar-cli/src/exit.rs` — exit codes
- `tools/stellar-cli/src/json.rs` — strict JSON reader and writer
- `tools/stellar-cli/schema/cli-result.v1.schema.json` — JSON Schema for the envelope
- `tools/stellar-cli/tests/` — edit results, Git operations, exports and the fixtures they use
- [ADR-0005 — Three-layer agent tool architecture](../adr/ADR-0005-agent-tool-layers.md "Layer responsibilities and dependencies for agent tools")
- [ADR-0020 — Approved external dependencies for the agent tool layers](../adr/ADR-0020-agent-tool-dependencies.md "External packages approved for agent tools")
- [Phase XXIV of the implementation plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "Implementation tasks for the headless CLI and Git driver")
- [Crate map](crate-map.md "Internal crates and their responsibilities")
