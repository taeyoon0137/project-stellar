# Project Stellar technical architecture

**English** · [한국어](PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md "국문 기술 아키텍처 읽기")

> This design baseline includes future requirements. For the current platform scope, see [ADR-0006 Windows support deferral](adr/ADR-0006-windows-support-deferred.md "Read the decision on Windows support deferral") (macOS only). For implementation evidence, see the [task ledger](../planning/task-status.yaml "Check task status and verification records"). [Section 35 on file format publication](#35-file-format-publication-roadmap "Review file format publication roadmap") covers the separate decision to publish a stable file format.

- Status — Architecture Baseline Draft
- Baseline date — 2026-06-23
- Product — Stellar desktop application
- Audience — Product planners and engineers working on the client, core, rendering, file formats and Git integration
- Scope — Technical architecture and product requirements
- Out of scope — Detailed UX, screen layouts and visual style guides

---

## 1. Purpose

This document establishes the technical baseline for Stellar. Use it as the primary reference for implementation decisions about module boundaries, performance contracts, file formats, Git behavior, the document model and the scope of the roadmap.

The latest decisions supersede earlier proposals. Numerical targets that remain open are tracked separately for benchmarking or implementation verification and carry no product guarantees.

---

## 2. Product definition

Stellar helps teams **design the user experience of a product**. Designers define what people want to accomplish, what they see and choose, how the product responds and what they can do next. This covers success, failure, cancellation, going back and trying again.

In [Flow-based product design](design/flow.md "See how Flows lead to screens"), **a Flow abstracts the user experience around a single purpose**. In the [design process](design/flow.md#design-process "From concrete experiences to shared Flows"), designers can start with a Scenario for one case, a User Flow for known branches or a Flow for a known purpose and boundary. They design the required screens one at a time within the Flow.

Designers move among three modes to edit and review the same design. Scenario follows one path through a task. User Flow shows multiple paths and their branches. Flow shows actions and calls between Flows. Behavior edits in all three modes update the same Flows and the design elements they reference. Preserve the original expectations for comparison with current paths until the designer explicitly revises them.

Designers specify how the experience changes for the user. For example, when identity verification expires, what message appears, which entries remain and how does the product offer another attempt? Stellar's scope excludes authoring API specifications, data models and business rules, as well as producing standalone artwork or finished product code.

Every project must be reusable as a design package in other projects. For example, designers can call an identity verification Flow or place a design system component on a screen. Screens, components and elements have distinct roles. Frames handle layout.

Git and agents help people collaborate on the same design and review changes together. Responsive editing lets designers try alternatives and immediately see their effects.

The following technical requirements support these goals.

1. Target 5–10 ms from receiving input to submitting the updated frame to the GPU and scheduling presentation.
2. Share a core across macOS and Windows and provide a native application shell for each operating system.
3. Manage product design data in actual project folders using Git.
4. Support staging individual design objects and properties, semantic diffs and semantic conflict resolution.
5. Process platform-specific UI elements, design tokens, conditions and component bindings deterministically.
6. Define extension points for external AI agents, MCP, plugins and code generation.

Stellar uses asynchronous collaboration through Git. When an external tool saves a design in the open working tree, Stellar automatically shows the updated design and where it changed ([§22.5 External file changes](#225-external-file-changes "Review external file changes")). Cloud document hosting and real-time co-editing are outside its scope.

---

## 3. Core architectural principles

### 3.1 Determinism

Given the same project data, fonts, Target Profile and rendering settings, macOS and Windows must produce identical layouts, line breaks, state evaluations and semantic structures.

### 3.2 Incremental processing

Document edits must avoid full recomputation. Update only the affected tokens, bindings, layout, scene graph, GPU resources and storage chunks.

### 3.3 Git as the source of truth

The system Git executable runs all Git commands. Stellar’s Git UI provides a porcelain layer over it without reimplementing Git.

### 3.4 Document state and edit history

Changes in the Git working tree reflect differences between the last commit and the current saved state. Undo and redo track user edits in the current session independently of Git history.

### 3.5 Native shells and a shared core

Use native windows, menus, accessibility features, standard input controls and operating system integration. The shared Rust core owns the document model, layout, expressions, rendering semantics, storage, semantic diffs and merges.

### 3.6 A data model suitable for publication

Design the file format and its semantics for eventual publication. Early versions make no formal public specification or compatibility commitments until the format stabilizes.

---

## 4. Scope and non-goals

The [product roadmap](roadmap/README.md#scope "User journeys, priorities and verification evidence") orders work around overlaying paths, extracting shared Flows, connecting screens and comparing the experience with the original intent. The [initial release](roadmap/acceptance.md#release "Requirements after the first hands-on review") requires external file edits, Git collaboration, the in-app agent, external MCP access and task skills. [Product acceptance](roadmap/acceptance.md#product "Verify two integrated design packages") repeats collaboration checks with design packages connected. The [Windows deferral](adr/ADR-0006-windows-support-deferred.md#decision "Deferred Windows work and verification") applies to Windows-specific conditions.

### 4.1 Initial release scope

- Creating, opening and cloning project folders
- Editing documents, Frames, Fragments, graphics, text and images
- Components, properties, slots, tokens, bindings and conditional expressions
- View variables and combinable Variants with nullable conditions
- Shared semantics for layout, state and accessibility
- Rendering with Metal and Direct3D 12
- Deferred autosave, generation-based storage and recovery snapshots
- System Git integration
- Semantic status and diffs
- Staging and unstaging individual objects and properties
- Committing and pushing
- Semantic conflict resolution
- Git-based external libraries
- Schema migration
- [In-app agent](adr/ADR-0005-agent-tool-layers.md#initial-release "Launch timing and the existing connection policy") connected through a CLI the user installed and signed into, and the `stellar-mcp` bridge for external clients
- Per-connection permissions for reading, proposing and applying edits, locks, evidence, attribution, interruption and user-controlled undo
- [Shared task skills and topic guidance](roadmap/acceptance.md#feature-updates "Tool, skill and verification updates for each design feature")

### 4.2 Roadmap

- A built-in native PTY terminal
- PNG and SVG export
- Plugin runtimes for HTML/CSS/JavaScript and Rust/WASM
- Code generation for the web, Apple platforms and Android from CSS-based properties, Context, state machines and motion ([ADR-0024 CSS property semantics](adr/ADR-0024-css-based-design-properties.md "Read the decision on CSS property semantics"), [ADR-0025 prototyping, Context and code generation](adr/ADR-0025-prototyping-context-codegen-direction.md "Read the decision on prototyping, Context and code generation"))
- A node-based prototyping editor built on CSS-based properties and state machines ([ADR-0025 prototyping, Context and code generation](adr/ADR-0025-prototyping-context-codegen-direction.md "Read the decision on prototyping, Context and code generation"))
- Declarative [Component Context (§14.5)](#145-component-context "Review Component Context declarations") ([ADR-0025 prototyping, Context and code generation](adr/ADR-0025-prototyping-context-codegen-direction.md "Read the decision on prototyping, Context and code generation")). The initial release only reserves storage identifiers.
- A Merge Composer that combines any two snapshots into a third result
- The headless `stellar` command and CI tools. As [L1 file tools](adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Read the decision on the standalone CLI") independent of AI, these can ship with the app as soon as they are ready ([ADR-0005 §7 distribution and command installation](adr/ADR-0005-agent-tool-layers.md#7-배포와-명령줄-설치 "Read the decision on distribution and command installation")).
- Restoring undo and redo history across sessions
- A project integrity diagnostics panel
- A dedicated UI for advanced Git features
- Windows ARM64 support

### 4.3 Permanent non-goals and features excluded from the core

- A real-time collaborative editing server run by Stellar
- An official collaboration model based on CRDTs or operational transformation (OT)
- Stellar’s own AI model or agent runtime
- Two-way synchronization between generated code and Stellar documents
- PDF export in early versions
- Automatically converting ordinary Git repositories into Stellar projects

Third-party plugins may eventually support real-time collaborative editing. The core Stellar data model excludes collaboration metadata.

---

## 5. Supported platforms and reference hardware

### 5.1 Operating systems and CPUs

| Platform | Minimum OS | CPU architecture | Initial support |
|---|---|---|---|
| macOS | macOS 26.0 | Apple silicon `arm64` | Supported |
| Windows | Windows 11 | `x64` | Deferred ([ADR-0006 Windows support deferral](adr/ADR-0006-windows-support-deferred.md "Read the decision on Windows support deferral")) |
| Windows | Windows 11 | `ARM64` | On the roadmap |
| macOS | macOS 26.0 | Intel `x86_64` | Unsupported |

Stellar provides no compatibility layer for older operating systems.

The decision of 2026-11-14 ([ADR-0006 Windows support deferral](adr/ADR-0006-windows-support-deferred.md "Read the decision on Windows support deferral")) defers Windows support. For now, Stellar supports only macOS. The core stays platform-neutral so Windows work can resume.

### 5.2 Reference hardware for performance

| Platform | Reference device |
|---|---|
| macOS | Apple M1 with 16 GB of memory |
| Windows | A six-core CPU from around 2020, 16 GB of memory and an integrated GPU supporting DirectX 12 |

Stellar may run on less capable hardware. The performance contract does not cover those devices.

### 5.3 Document sizes covered by the performance contract

| Metric | Upper bound |
|---|---:|
| Nodes in the entire project | 1,000,000 |
| Nodes in the active document | 200,000 |
| Nodes visible in one frame | 20,000 |
| Component instances in the active document | 50,000 |
| Component nesting depth | 64 |
| Documents open at once | 10 |
| Total project assets | 20 GB |

Verify the performance contract using standard scenarios within these limits on the reference hardware.

---

## 6. Interaction performance contract

### 6.1 Measurement interval

```text
T0  Stellar receives an operating system input event
T1  Event coalescing, coordinate conversion and hit testing finish
T2  Stellar creates a command and applies the document transaction
T3  Incremental updates to tokens, bindings and layout finish
T4  Updates to the scene snapshot and render graph finish
T5  Stellar submits GPU commands and schedules presentation
```

The primary metric, `Logical Interaction Latency`, is `T5 - T0`. Track the time when the display’s pixels change separately, since it also depends on GPU execution, the operating system compositor and the display refresh rate.

### 6.2 Stage budgets

| Stage | Target | Hard limit |
|---|---:|---:|
| Input delivery and event coalescing | 0.15 ms | 0.30 ms |
| Hit testing and interaction handling | 0.35 ms | 0.75 ms |
| Command creation and document changes | 0.50 ms | 1.00 ms |
| Dependency, token and binding reevaluation | 0.60 ms | 1.00 ms |
| Incremental layout | 1.00 ms | 1.75 ms |
| Scene snapshot update | 1.00 ms | 1.75 ms |
| Render graph and command encoding | 0.75 ms | 1.25 ms |
| GPU submission and presentation scheduling | 0.20 ms | 0.50 ms |
| Scheduling and memory headroom | 1.40 ms | 1.70 ms |
| **Total** | **5.95 ms** | **10.00 ms** |

### 6.3 Acceptance criteria

| Metric | Limit |
|---|---:|
| p50 | ≤ 5 ms |
| p95 | ≤ 7 ms |
| p99 | ≤ 9 ms |
| Any single interaction under Stellar’s control | ≤ 10 ms |
| Interactive GPU execution time | p99 ≤ 4 ms |
| Presentation queue depth | At most 1 frame |
| Continuous time spent on a single operation on the UI or document thread | At most 2 ms |

Classify delays outside Stellar’s control separately, including OS preemption, driver stalls and power state transitions. Averages alone cannot determine release readiness.

### 6.4 Requirements by operation

- Pan, zoom, drag, resize and rotate must reach presentation scheduling within 10 ms.
- Hover, selection and handle display target 5 ms with a hard limit of 8 ms.
- Changes to a single property, token or text value must take at most 10 ms.
- Changes must propagate to visible component instances within 10 ms.
- Undo and redo must reflect changes in the current view within 10 ms.
- Large pastes, deletions and token replacements must provide initial visual feedback within 10 ms. Process the full operation in chunks.
- Keep saving, Git, network operations and external processes off the synchronous interaction path.
- On a font, image or shader cache miss, show a low-cost fallback first and refine it asynchronously.

---

## 7. Source repository and monorepo

Stellar’s source lives in a single monorepo.

```text
stellar/
├── apps/
│   ├── macos/
│   └── windows/
├── crates/
│   ├── document/
│   ├── commands/
│   ├── history/
│   ├── expressions/
│   ├── bindings/
│   ├── layout/
│   ├── scene/
│   ├── renderer-core/
│   ├── renderer-metal/
│   ├── renderer-d3d12/
│   ├── text/
│   ├── storage/
│   ├── semantic-diff/
│   ├── semantic-merge/
│   ├── git-porcelain/
│   ├── dependencies/
│   └── diagnostics/
├── schemas/
├── sdk/
├── tests/
├── benchmarks/
└── tools/
```

### 7.1 Internal Git submodule policy

Keep the core, schemas, platform apps and renderers together in the monorepo. They must evolve together, so a single atomic commit must be able to change them all.

Only external code that meets every condition below may qualify for a submodule exception.

- It ships independently of Stellar.
- It must be pinned to an exact commit.
- It rarely changes in the same pull request as Stellar’s own code.
- It is unavailable through standard package managers.

A separate Git-based dependency system manages the design libraries that users reference in their projects. Source code submodules play no role in that system.

---

## 8. Runtime architecture overview

```mermaid
flowchart LR
    Mac[macOS AppKit/SwiftUI Shell]
    Win[Windows WinUI 3 Shell]
    FFI[Stable C ABI / Generated Bindings]
    Core[Stellar Rust Core]

    Mac --> FFI
    Win --> FFI
    FFI --> Core

    Core --> Doc[Document & Command Engine]
    Core --> Bind[Token / Expression / Binding]
    Core --> Layout[Layout Engine]
    Core --> Scene[Immutable Scene Snapshots]
    Core --> Storage[Project Store]
    Core --> Sem[Semantic Diff / Merge]
    Core --> Git[System Git Porcelain]

    Scene --> Metal[Metal Backend]
    Scene --> D3D[D3D12 Backend]
```

### 8.1 Platform shells

#### macOS

- Swift
- AppKit as the primary framework
- SwiftUI where appropriate
- Liquid Glass and native OS windows, menus, input and accessibility

#### Windows

- C++/WinRT
- WinUI 3
- Native windows, menus, input and accessibility based on Fluent

Platform shells have no ownership of document semantics or the file format. Stellar’s main UI excludes Electron, the DOM and WebView. WebView is reserved for hosting isolated plugin interfaces in the future.

### 8.2 Boundary between the shared core and platform shells

- Use a stable C ABI or generated FFI bindings.
- Keep internal Rust types out of the ABI.
- Use handles, plain old data (POD), versioned messages and explicit lifetime management.
- Pass high-frequency input through small, fixed-size structures or a ring buffer.
- Transfer large volumes of document data as snapshots or commands to avoid repeated FFI round trips.

---

## 9. Process and threading model

### 9.1 Process boundaries

The app process runs the following components.

- Native application UI
- Document model
- Commands, undo and redo
- Layout
- Scene snapshots
- Metal and D3D12 renderers

The following components run in separate processes.

- System Git
- The shell for the planned built-in terminal
- External CLIs such as Claude Code and Codex
- Future plugins that require elevated privileges
- File parsing and thumbnail workers as needed

Keep interprocess communication off the critical input, editing and rendering paths.

### 9.2 Threads in the app process

```text
Native UI Thread
  └─ Receives events, handles native UI and integrates IMEs and accessibility

Document Thread
  └─ Sole document writer, applies commands in order and handles undo and redo

Render Thread
  └─ Reads immutable scene snapshots and builds and submits GPU commands

Worker Pool
  ├─ Text shaping
  ├─ Tessellation
  ├─ Image decoding
  ├─ Serialization for storage
  └─ Cache creation
```

Never allow multiple threads to write to the document model concurrently. Apply worker results only when the input hash and document generation still match the current state.

### 9.3 Passing document data to the renderer

- Use an immutable, incremental `SceneSnapshot`.
- Share unchanged data structurally with the previous snapshot.
- The render thread reads without locks.
- The document thread never waits for rendering to finish.
- Discard stale render results by generation number.
- Reclaim snapshots through reference counting or epoch-based reclamation.

---

## 10. Rendering architecture

### 10.1 Shared layer and backends

```text
Document Graph
  → Incremental Style / Token / Binding Evaluation
  → Incremental Layout
  → Retained Scene Graph
  → Immutable Scene Snapshot
  → Visibility Culling / Dirty Region
  → Render Graph
  → Metal or Direct3D 12
```

The shared Rust layer handles the following responsibilities.

- Scene graph semantics
- Render graph
- Visibility culling
- Dirty regions
- Graphics and text caches
- Draw batching
- Rendering conformance rules

The platform backends handle the following responsibilities.

- GPU resource lifetimes
- Pipelines and shader variants
- Command encoding
- Queue submission and synchronization
- Swap chains or drawables
- Presentation scheduling

Isolate Metal and D3D12 behind the `RendererBackend` interface. The shared core must never reference platform GPU objects directly.

### 10.2 Cross-platform consistency

- Layout coordinates, line breaks, semantic colors and state evaluation results must match.
- Visual equivalence within explicit tolerances is required. Byte-for-byte pixel equality is unnecessary.
- Rendering conformance tests set tolerances for each shader, blending operation and filter.
- The app shells may look different because they use Liquid Glass and Fluent.
- The selected Target Profile determines how the canvas preview renders, regardless of the host operating system.

### 10.3 Color

- Perform internal color calculations and alpha compositing in linear color space.
- Store color space metadata alongside color values.
- Support sRGB and Display P3 initially.
- Provide gamut warnings when converting to the Target Profile.
- Use the same calculation rules for gradients, blending, blurs and shadows on both backends.
- Leave HDR out of the initial release and keep the schema extensible.

### 10.4 Caching

Use a multilevel cache with memory budgets.

Retain these items in priority order.

1. The current document model
2. The current scene snapshot
3. GPU resources needed for the current view

Evict these items first, in order.

1. Thumbnails of inactive documents
2. Mipmaps of offscreen images
3. Tessellation data that can be regenerated
4. Infrequently used glyph atlas pages

Monitor CPU and GPU memory pressure and adjust the budgets dynamically.

---

## 11. Text architecture

### 11.1 Text in designs

Text layers, component copy, previews and future exports use a shared deterministic text engine.

- HarfBuzz shaping
- Shared Unicode bidirectional text handling
- Shared line breaking
- Explicit font fallback
- Shared font metrics
- A shared pipeline for glyph outlines and atlases
- Identical glyph positioning and line breaks across platforms given the same fonts and settings

The shared engine also determines the final layout when editing text on the canvas. Integrate Korean, Chinese and Japanese IMEs, dead keys, dictation and the clipboard through native input services.

### 11.2 Text in the application UI

Use native controls for the following text.

- Layer, page and document names
- Search and command input
- Property panel fields
- Token, branch and commit names
- Settings and dialogs
- Git commit messages

Use AppKit text controls on macOS and WinUI text controls on Windows.

### 11.3 Font sources

- `Project Font`
- `System Font`
- `External Font`

Each project records the following information.

- Font file content hash
- Face index
- Variation axes
- OpenType feature settings
- Fallback rules

Include fonts needed for reproducibility in project assets or version-pinned packages. Allow system fonts and flag the risk that they may be missing in other environments. Only store fonts in Git if their licenses permit it.

---

## 12. Document domain model

### 12.1 Persistent IDs

Every persistent object has a 128-bit UUIDv7 `StableId`.

- IDs are independent of names, paths, parents and content.
- IDs survive property changes, moves, renames and transfers between chunks.
- Duplicating or pasting assigns new IDs throughout the copied graph.
- Deleted IDs cannot be reused.
- On an ID collision during an external import, Stellar remaps the affected graph atomically.
- Timestamps do not determine hierarchy or layer order.

The runtime may use a separate, densely allocated `EntityId`.

### 12.2 Basic nodes

```text
Definition Resources
├─ ViewDefinition
├─ ComponentDefinition
└─ ControlContractDefinition

Scene Nodes
├─ Frame
├─ Fragment
├─ Shape
├─ Path
├─ Text
├─ Image
└─ ComponentInstance
```

A `ViewDefinition` owns a root Frame.

Product design [distinguishes screens, components and elements by their roles](design/flow.md#screens-and-ui-elements "Compare screens, components, elements and frames"). Users encounter screens, designers reuse components, and elements display information or accept input. The list above describes the current document structure. Screens and components can both own a root Frame, so ownership alone cannot distinguish them.

### 12.3 Frame

A Frame is the basic container. It can combine the following capabilities.

- Layout
- Paint
- Children
- Clip
- Semantic Contract
- Interaction Contract
- State Machine

A `Control` is a Frame with semantic and interaction contracts. It has no separate persistent node type.

### 12.4 Fragment

A Fragment is a purely structural node.

A Fragment can have the following attributes.

- Name
- StableId
- Child order
- Lock state
- Visibility
- Editing metadata

Fragments cannot have the following properties.

- A layout box of their own
- A coordinate system
- Background, borders, padding or clipping
- Transform
- Opacity
- Blend
- Mask
- Filter

Convert a Fragment to a Frame to apply transforms or effects. Export removes the Fragment and places its children directly under its parent.

### 12.5 Initial Control contracts

The initial release includes four built-in contracts.

- Button
- TextInput
- Modal
- List

The file schema keeps this list open so contracts can be added or removed later.

The following examples show how Frames acquire each contract.

```text
Button = Frame + Action Semantic + Activate/Focus Contract
TextInput = Frame + Editable Value + Text Input/IME/Focus Contract
Modal = Frame + Overlay + Focus Scope + Dismiss Contract
List = Frame + Collection + Navigation/Selection Contract
```

Button and List combine to form controls such as RadioButton without introducing a new primitive node. Visual composition and accessibility semantics remain separate.

### 12.6 Nondestructive modifier stack

Graphics nodes retain their original geometry and carry an explicitly ordered stack of modifiers.

Examples include the following operations.

- Transform
- Boolean
- Stroke expansion
- Corner processing
- Mask and clip
- Fill and stroke
- Shadow and blur
- Blend and opacity

Each modifier has a StableId and can be edited, disabled, reordered, diffed and merged independently. A dependency graph tracks modifiers that reference other nodes and prevents cycles. Destructive conversion to a Path requires an explicit user action.

### 12.7 Child order

Array indices do not identify children. A separate deterministic OrderKey supports concurrent insertions on different branches and predictable merges. Benchmarks and merge tests will inform the final choice of algorithm.

### 12.8 Runtime storage

Alongside persistent `StableId` values, Stellar uses dense `EntityId` values at runtime.

- Property storage in arenas or structures of arrays
- Minimal per-node heap allocations
- Spatial indices for visibility and hit testing
- A dependency DAG for tokens, bindings, components and Context
- Caches for layout, text shaping and path tessellation
- A bidirectional StableId ↔ EntityId index
- Lazy materialization of inactive chunks

The runtime memory layout can differ from the object hierarchy in the document schema. This lets the storage format remain stable as interaction performance improves.

---

## 13. Layout engine

Stellar computes canvas layout independently of the platform's CSS, Auto Layout, SwiftUI and Compose engines.

The shared deterministic model supports these layout features.

- Free positioning and absolute coordinates
- Stack and flex layouts
- Grid
- Overlay
- Anchors and constraints
- Content-based sizing
- Minimum and maximum sizes
- Aspect ratios
- Responsive conditions

The Target Profile Adapter checks whether Web, Apple and Android targets can represent the shared result. When a target cannot represent a setting exactly, the adapter reports a diagnostic such as `unsupported`, `approximated` or `fallback` so the discrepancy is visible.

CSS longhand properties define the canonical names, value syntax, units, box semantics and layout semantics of design properties ([ADR-0024 CSS property semantics](adr/ADR-0024-css-based-design-properties.md "Read the decision on CSS property semantics")). Git stores readable properties ([§19 Project folder and file structure](#19-project-folder-and-file-structure "Review project folder and file structure")). The shared engine uses internal property keys for deterministic calculations. Each longhand maps to one property key, the unit of property-level merging ([§27.1 Three-way merge by property](#271-three-way-merge-by-property "Review three-way merge by property")) and value binding. Every declaration Stellar accepts must produce the same result as its CSS equivalent. [The design property model](design/property_model.md "Review CSS mappings and exceptions") lists permitted exceptions and detailed mappings.

---

## 14. Tokens, expressions and bindings

### 14.1 Visual expression editing

Users build conditions and operations in a graphical expression editor. A typed expression AST is the internal source of truth.

Each AST node has a StableId and supports semantic diff and merge.

Supported types include the following.

- Number
- Boolean
- String
- Length
- Percentage
- Angle
- Duration
- Color
- Gradient
- Shadow
- Typography
- Enum
- Resource reference
- Component reference
- Structured token

The editor supports these operations.

- Arithmetic with `+`, `-`, `×`, `÷` and remainder
- Functions including `min`, `max`, `clamp`, `abs`, `round`, `floor` and `ceil`
- Interpolation, range mapping and unit conversion
- Comparison and logic
- `if`, `else`, `switch`, `match`
- Limited string concatenation, replacement and formatting
- Color mixing, opacity adjustments and color space conversion

The following examples illustrate the type rules.

```text
length + length  → length
length × scalar  → length
length ÷ length  → number
length + color   → type error
```

Expressions cannot use the following.

- Arbitrary JavaScript
- File, network, Git or terminal access
- The current time or nondeterministic random numbers
- Global state changes
- Arbitrary loops or recursion
- Unregistered external functions

Stellar completes type checking and dependency analysis when an expression changes. During interaction, it evaluates only validated ASTs or bytecode.

### 14.2 A unified interface for value binding

All properties use the same Value Binding interface. The UI presents property drilling, variables and Context together.

A binding can draw from any of these sources.

- A fixed value
- A token
- Another property
- A component property
- A value passed down from an ancestor
- A conditional or arithmetic expression
- A platform-specific or state-specific value

A typed binding graph records these relationships internally.

```text
ValueNode
├─ StableId
├─ ValueType
├─ Scope
├─ Expression
├─ Dependencies
└─ Provenance
```

Stellar must be able to trace a final value back through the tokens, conditions, properties and providers that contributed to it.

### 14.3 Component boundaries and property drilling

Property drilling applies at `ComponentDefinition` boundaries. Ordinary layers do not create boundaries.

- Property values can cross a component boundary only through a public component property.
- A parent instance cannot directly edit a nested instance's properties.
- Define a property on the parent ComponentDefinition and bind it explicitly to the child property.
- A value crossing multiple boundaries requires a property at each boundary.
- Ordinary Frames and Fragments do not create drilling boundaries.
- [Component Context (§14.5)](#145-component-context "Review Component Context declarations") is an exception. It crosses boundaries through a `ContextRequirement` declared in the consuming component's public interface, without a property at each boundary ([ADR-0025 prototyping, Context and code generation](adr/ADR-0025-prototyping-context-codegen-direction.md "Read the decision on prototyping, Context and code generation")).

The UI can automate creation of the required properties and binding chains. The model stores them as explicit interfaces.

```text
App.theme
  → Card.theme
    → Button.theme
      → Button.background
```

### 14.4 Orphaned bindings

If deleting a property or changing its type breaks a binding, Stellar keeps the binding.

- Preserve the source and target StableId values.
- Preserve the last valid type.
- Preserve the drilling path.
- Record where and why the binding broke.
- Render with the target property's declared default.
- Require a valid default for every public property.
- Never persist or use the last successfully computed value as data.

A diagnostics UI for broken bindings and missing resources across the project is on the roadmap.

### 14.5 Component Context

Context is a **declared interface** for supplying and consuming values within a subtree. [The property requirement at each boundary (§14.3)](#143-component-boundaries-and-property-drilling "Review component boundaries and property drilling") applies to property values. Context crosses boundaries only through the `ContextRequirement` declaration defined here. This is the exception in [§14.3 component boundaries](#143-component-boundaries-and-property-drilling "Review component boundaries and property drilling"). Declared Context consumption is explicit and complies with [the ban on implicit references in §15.1](#151-editing-instances "Review editing instances") ([ADR-0025 prototyping, Context and code generation](adr/ADR-0025-prototyping-context-codegen-direction.md "Read the decision on prototyping, Context and code generation")). Context is on the roadmap. The initial release only reserves storage identifiers ([§4.2 Roadmap](#42-roadmap "Review roadmap")).

- A `ContextKey` is a resource with a StableId, name, type and required default. It has the same scopes as tokens (project, library or document).
- A `ContextProvision` attached to a node assigns one value to one key and applies to the subtree in the expanded instance tree.
- To read Context inside a ComponentDefinition, declare a `ContextRequirement` in its public interface. Intermediate components need no further declarations.
- Context is one of the sources available to Value Binding.
- Resolution uses the nearest ancestor provision, falling back to the key's default. Inner provisions shadow outer ones. If a provision reads its own key to compute its value, the read resolves to the outer value.
- Slot content resolves in the scope where it was authored. From the slot host, lookup skips the component's internal ancestors and resumes at the instance's position. Slot content can see internal provisions only for public keys the Slot declares in its public interface.
- The binding cycle check rejects cycles before saving.
- The provenance path records the provision node. The UI must let users navigate to the ancestor that supplied the value.

Use [property drilling (§14.3)](#143-component-boundaries-and-property-drilling "Review component boundaries and property drilling") for parameters specific to a component. Reserve Context for values that apply to an entire subtree, such as theme or density.

---

## 15. Components and instances

### 15.1 Editing instances

Users can make the following changes.

- Change public property values.
- Override styles, text and visibility where permitted.
- Insert content into public slots.
- Control nested properties explicitly exposed through property drilling in the parent ComponentDefinition.

The following operations are prohibited.

- Editing the internals of a nested instance directly
- Making arbitrary structural changes outside the source definition
- Implicitly referencing objects across component boundaries

To edit freely, explicitly detach the instance. Stellar stores only the overrides as sparse data keyed by `StableId + PropertyPath`, without duplicating the source.

### 15.2 Slots

A ComponentDefinition must explicitly expose each slot. Instances cannot add arbitrary children elsewhere.

### 15.3 State machines

Components can have declarative state machines built in the graphical editor.

- Typed state variables
- Events
- Conditions
- State transitions
- Resulting actions

The initial event set covers the following interactions.

- Activation and clicks
- Text input
- Focus and blur
- Keyboard
- Selection
- Enabling and disabling
- Opening and dismissing modals

State machines cannot execute arbitrary JavaScript. Use public properties and property drilling to change nested instance state. Direct changes are prohibited.

---

## 16. View variables and variant combinations with nullable conditions

Stellar does not persist runtime state from previews. To preserve a particular screen state, define variables on the ViewDefinition itself and specify variant overrides.

```text
ViewDefinition
├─ View Variables
├─ Base Structure
├─ Variant Rules
└─ State Machine
```

For example, a View might declare these variables.

```text
cartState: empty | populated
paymentState: idle | processing | error | completed
device: compact | regular
```

Each variable in a variant condition is nullable.

```text
device = compact, paymentState = null
→ applies to all compact devices

device = null, paymentState = error
→ applies to the error state on every device

device = compact, paymentState = error
→ applies additional overrides only to this combination
```

A `null` condition is a wildcard that leaves the variable unconstrained. Types that need an actual null value represent it with `ExplicitNull`.

Overrides apply in the following order.

```text
Base View
→ Matching general variants
→ More specific variant combinations
```

- Missing combinations contribute no overrides.
- Unspecified properties inherit their values from the base or a general variant.
- When two variants specify the same property, the more specific variant takes precedence.
- Equally specific rules that assign different values to the same property cause an error.
- Variants can add, delete, move or replace ordinary layers.
- Changes inside nested components must go through properties, property drilling or slots.
- All structural overrides are patches keyed by StableId.

State changes from clicks during a preview remain in session memory and leave the project and Git unchanged.

---

## 17. Target profiles and platform capabilities

### 17.1 Profile types

- Apple profiles specify the target platform and minimum OS version.
- Android profiles specify the API level and UI system version.
- Web profiles specify the browser baseline and sets of CSS and accessibility capabilities.

Projects pin the versions of profile and capability definitions. Updating Stellar alone does not change a target profile.

### 17.2 Shared structure and platform overrides

A single shared layer and component structure serves as the source of truth. Sparse overrides record only the differences for each target profile.

Example capability states include the following.

- `native`
- `approximated`
- `unsupported`
- `deprecated`
- `fallback`

Filters can disable elements or properties a particular platform does not support.

### 17.3 Code generation

The roadmap covers one-way code generation only.

- The Stellar document is the source of truth.
- Export adapters may target Web, Apple and Android.
- Generated code cannot be imported back or synchronized automatically.
- Identical inputs produce identical output.
- Diagnostics flag unsupported and approximate conversions.
- Inputs include CSS-based properties, Context, state machines and motion definitions. The capability registry manages mappings for individual properties. [ADR-0024 CSS property semantics](adr/ADR-0024-css-based-design-properties.md "Read the decision on CSS property semantics") defines the CSS vocabulary, semantics and Web mappings. [ADR-0025 prototyping, Context and code generation](adr/ADR-0025-prototyping-context-codegen-direction.md "Read the decision on prototyping, Context and code generation") covers code generation inputs and mappings for Context and motion.

---

## 18. Accessibility semantics

The accessibility tree is independent of the visual layers.

It supports the following data.

- role
- label
- value
- state
- action
- reading order
- grouping relationships

A radio control built from Buttons can still carry `radio` and `radiogroup` semantics. The target adapter translates the tree into the accessibility structures for Apple, Windows, Web and Android.

Diagnostics can flag the following issues.

- Missing accessible name
- Invalid nesting of semantic roles
- Inaccessible by keyboard
- Mismatch between reading order and visual order
- Missing selection state

Stellar's own UI uses each operating system's native accessibility APIs.

---

## 19. Project folder and file structure

Stellar opens the project folder directly. No single package file is required.

In [text-source projects](spec/text-source-v4.md "Review YAML file layout and reference rules"), the app, CLI and MCP read the same `design/**/*.stellar.yaml` files. Git tracks imported assets and source files organized by semantic unit, including Views, [component definitions](spec/component-source-v1.md "Inspect the component source file format") and token sets. Each component definition has its own file. The StableId inside the file identifies the same object across renames and moves.

The layout below is representative. Large Views can reference subfiles. Additional documents can use `design/documents.stellar.yaml` and `design/documents/<slug>/`. See [ADR-0122 chunk cache migration](adr/ADR-0122-chunk-cache-out-of-git.md "Read the decision on chunk cache migration") for migration of the legacy `design/current`, `design/generations/` and `design/objects/` paths.

```text
ProjectName/
├── .git/                      # Regular repository
│   or .git                    # Gitfile for a linked worktree
├── stellar.yaml
├── stellar.lock.yaml
├── .gitignore
├── .gitattributes
├── design/
│   ├── document.stellar.yaml
│   ├── pages/<page>/<view>.stellar.yaml
│   ├── components/<name>-<hash12>.stellar.yaml
│   ├── interfaces/<name>-<hash12>.stellar.yaml  # Optional
│   ├── flows/<id>.stellar.yaml
│   ├── tokens/<set>.stellar.yaml
│   ├── assets/catalog.stellar.yaml
│   └── context.stellar.yaml                     # Optional
├── assets/
│   └── <prefix>/sha256-<content-hash>.<ext>
└── .stellar/
    └── cache/                                  # Excluded from Git
        ├── text-source.stamp
        └── chunks/
            ├── current
            ├── generations/
            └── objects/
```

Recovery snapshots live outside the project folder in the operating system's Application Support or App Data directory.

[Screenless Flow sources](guides/stellar-cli.md#flow-source "Save each Flow separately and resolve by ID") are optional. Definitions and call sites have distinct IDs. Document writes, deletion plans and document cache keys exclude these sources. An absent collection reads as empty. See the [Flow storage decision](adr/ADR-0173-flow-source.md "Restricted YAML and individual writes") for the internal format.

Flow folders and filenames organize the library. Calls resolve by definition ID after a move within `design/flows/`. See [Flow reference resolution](adr/ADR-0183-flow-references.md "Handling ambiguous IDs and broken links").

### 19.1 Projects and Git

- The `stellar.yaml` file and the `.git` directory or gitfile share the same root.
- Each project root corresponds to one Git worktree.
- A linked worktree opens as an independent project.
- Multiple worktrees from one repository can be open simultaneously.
- Multi-root workspaces are on the roadmap.

Stellar does not automatically convert a regular Git repository by adding `stellar.yaml`.

### 19.2 Cross-platform path rules

- Reject characters and names reserved by Windows.
- Reject paths that differ only in case.
- Normalize Unicode to NFC.
- Use `/` as the internal path separator.
- Place no restrictions on user-defined layer names.
- Use each text format's naming rules for source paths and ContentHash for asset files.

### 19.3 Symbolic links

Stellar permits symbolic links to files and directories both inside and outside the project.

- Track the link itself in Git.
- Never copy external targets automatically.
- Flag broken links and cycles.
- Watch external targets for file changes too.
- Warn when links may fail to resolve on another platform.
- In untrusted projects, keep the contents of external targets inaccessible to MCP, the terminal and agents.

---

## 20. YAML manifests and dependency locking

### 20.1 Separate files

- Users maintain project settings and dependency declarations in `stellar.yaml`.
- Stellar deterministically records exact resolution results in `stellar.lock.yaml`.

Git tracks both files.

### 20.2 YAML restrictions

Stellar uses a restricted subset of YAML 1.2.

The following features are prohibited.

- Duplicate keys
- Custom tags
- Anchors and aliases
- Multiple documents in one file
- Implicit types that different implementations interpret differently

Do not edit the lockfile by hand.

### 20.3 Examples

```yaml
schema_version: 1

project:
  id: 0195c530-3acd-7bc1-8414-c213f61cb965
  name: Project Stellar

target_profiles:
  - id: apple-desktop
    platform: apple
    minimum_os: "26.0"

  - id: web-modern
    platform: web
    baseline: modern

dependencies:
  design-system:
    source: git
    repository: git@github.com:example/design-system.git
    version: "v2.4.0"
```

```yaml
lock_version: 1

resolved:
  design-system@v2.4.0:
    repository: git@github.com:example/design-system.git
    commit: 8c5426e18c6e7d46f6a56a5b4237c84b5f3c58a1
    content_hash: sha256:example
    schema_version: 4
```

---

## 21. Chunk storage architecture

### 21.1 Selected model

The [save path](../crates/project/src/document_io/session.rs "Inspect the order of source writes and cache updates") checks the base hashes of changed source files and records the changes in one journaled transaction. It then updates the local chunk cache and records the source and cache pair in `.stellar/cache/text-source.stamp`. After an external source change, Stellar can rebuild the cache from the updated source. Generation replacement and garbage collection below apply to the local cache.

Logical identity is independent of physical storage.

```text
Logical identity: immutable ChunkId
Physical object: ContentHash(serialized bytes)
Manifest mapping: ChunkId → ContentHash
```

- Separate document and page manifests from layer subtree chunks.
- Prefer semantic boundaries such as Frame, Section and Component.
- Reserialize only changed chunks.
- Load inactive chunks lazily.
- Use separate chunk groups for component definitions, tokens and asset metadata.
- Splitting and merging chunks optimizes storage without changing document semantics.

Benchmarks on real documents will determine target chunk sizes and split thresholds.

### 21.2 Transactional saves by generation

```text
1. Write changed chunks to new ContentHash paths.
2. Validate the hash and schema of each chunk.
3. Write a new generation manifest containing the ChunkId → ContentHash mapping.
4. Validate the generation manifest.
5. Atomically replace the cache's current pointer.
```

Read complete cache generations only. Preserve the saved source if a subsequent cache update is interrupted.

### 21.3 Garbage collection

[Cache collection](../crates/project/src/cache.rs "Inspect cache retention and garbage collection") retains the current generation, recent valid generations and the generation referenced by the stamp. Only unreferenced objects past the grace period are eligible for removal. Read HEAD and the Git index from their respective sources. Cache collection must preserve tracked source files and recovery snapshots.

### 21.4 Alternatives and rationale

| Approach | Advantages | Drawbacks | Decision |
|---|---|---|---|
| One binary per document | Simple, efficient sequential loading | Small edits change large files and complicate partial loading and merging | Rejected |
| One file per object | Minimal change footprint | Hundreds of thousands of files impose costs on Git, file systems and antivirus scanners | Rejected |
| Mutable chunks at stable paths | Git sees modifications | Atomic generations, deduplication and corruption checks become complex | Rejected as a standalone model |
| Chunks keyed solely by ContentHash | Strong integrity and deduplication | Difficult to track a logical chunk across edits or produce semantic diffs | Rejected as a standalone model |
| Single database | Easy queries and partial updates | Poor fit for Git deltas, branching, recovery and conflict resolution | Rejected |
| Hybrid `ChunkId + ContentHash` | Balances logical tracking, immutable storage, atomicity and deduplication | Requires manifests and garbage collection | **Selected** |

---

## 22. Autosave, multiple windows and recovery

### 22.1 Delayed autosave

- Apply completed edits to the in-memory model immediately.
- After a short delay following the last input, save only changed source files asynchronously, then update the cache.
- Avoid repeated disk writes during continuous dragging or scrubbing.
- Flush on `Save Now`, when a window closes or when the app becomes inactive.
- Keep selection changes out of project files.
- Write to temporary files and replace the originals atomically.

Benchmarks will determine the debounce interval based on usability, SSD writes and how much work could be lost during recovery.

### 22.2 Multiple windows for one project

The same project can be open in multiple windows. Each window has its own in-memory document state and undo/redo stack.

- Record `BaseGeneration` when opening the window.
- Recheck the generation on disk when the window gains focus.
- If there are no local changes, the window can automatically load the latest generation.
- If there are local changes and the disk version changes, mark the window as stale.
- Compare the generation on disk with BaseGeneration immediately before saving.

When a conflict occurs, a dialog offers exactly two choices. The visual merge UI stays closed.

1. Save the entire version in the current window.
2. Load the latest version from disk and discard the current window's changes.

If autosave detects a conflict, it pauses and shows the same dialog. This policy applies only to save conflicts between windows of the same project. Git conflicts have a separate semantic conflict UI.

### 22.3 Crash recovery

Stellar manages temporary recovery snapshots and integrates with the operating system's recovery and relaunch facilities.

Stellar restores the following state.

- Unsaved document model
- Open documents and tabs
- Canvas position and zoom level in each window
- Selection in each window
- Active target profile

Recovery excludes the following.

- Undo/redo history
- Terminal processes and output
- External AI sessions
- Running Git commands

Stellar offers recovery only when a recovery snapshot is newer than the latest successfully saved generation. It deletes recovery data after a clean shutdown.

### 22.4 Recovering from corruption

- Validate chunk hashes and manifest references.
- If the current generation is corrupt, search for an earlier complete generation.
- Open a valid generation read-only and offer recovery options.
- Preserve corrupt data without overwriting it.
- If no valid generation is available, report diagnostics and avoid speculative partial reconstruction.

### 22.5 External file changes

Automatically display the **latest valid project state saved in the open working tree**. Apply the same rules to direct writes by editors, Git, scripts and CLI agents. Coordinating simultaneous writers and recovering overwritten intermediate saves are outside this scope. See the [user-facing acceptance criteria](design/flow.md#live-updates-from-saved-project-files "Review visible changes after external saves").

1. **Detect** — Collect changes to project sources, assets and permitted symbolic link targets. File events prompt a fresh read. A quiet interval alone cannot establish that a multi-file save or an external task has finished.
2. **Validate** — Check the file set, content hashes, schemas, references and asset integrity. Read again if the source changed during the read. While a save is incomplete or Git conflicts remain, retain the last valid view and identify the problem location. Retry automatically after correction.
3. **Apply** — Coalescing events or a full queue must never lose the last save. Retry without waiting for another file event. Discard stale reads that finish after a newer state has been applied. Valid intermediate states may appear during a series of saves or a branch switch. There is no requirement to display every intermediate state.
4. **Protect edits** — Compare again when an active gesture ends. With no unsaved edits, load a complete snapshot or apply one synthetic command. Users must be able to undo a synthetic command during the session. With unsaved edits, compare `LoadedBase / CurrentMemory / ExternalDisk`. Preserve independent edits and suspend autosave on conflict so the user can review both changes.
5. **Display** — Identify semantic changes and affected uses of shared definitions, then refresh the relevant views. Suppress repeated indicators for the window's own saves, cache rebuilds and semantically identical changes. Keep indicators out of project files.

For saves identified as coming from another Stellar window, [§22.2 window policy](#222-multiple-windows-for-one-project "Review multiple windows for one project") takes precedence. Headless `stellar` writes follow this section ([ADR-0005 §2 standalone CLI](adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Read the decision on the standalone CLI")). Label direct edits of unknown origin as external changes ([§31.6 Direct file edits](#316-direct-file-edits "Review direct file edits")). In-app agent permissions and locks remain subject to [§31 agent policy](#31-mcp-and-external-agent-roadmap "Review the MCP and external agent roadmap").

For verification, record the time from the last save to the visible change and count missed updates. Measure editing responsiveness during the same workload separately under [the interaction contract in §6](#6-interaction-performance-contract "Review interaction performance contract").

---

## 23. Undo/Redo

### 23.1 Scope

In the initial release, undo and redo are available only during the current session. Closing a window or project discards its history.

### 23.2 Unified history

Document edits and selection changes share one chronological stack.

- `Cmd/Ctrl+Z` undoes the last event.
- `Cmd/Ctrl+Shift+Z` reapplies it.
- Selection changes leave project files and Git untouched.
- Restoring a selection during undo creates no history event.
- Each window maintains its own stack.

### 23.3 Grouping

- Group a drag, resize or rotation from pointer down to pointer up as one event.
- For area selection, record only the final selection as one event.
- Group consecutive text input at the same position as one event.
- Combine short runs of keyboard movements or resize commands.
- Group each slider or scrub interaction from start to finish as one event.
- Omit canceled interactions and hover events.
- For future agent tasks, group all applied changes into one event when the task completes or the session ends. Mark interrupted work accordingly. Record a user-initiated reversal as a separate event ([§31.5 session lifetime and reverts](#315-completion-interruption-and-user-initiated-reverts "Review completion, interruption and user-initiated reverts")).

Define tool-specific exceptions only through the shared `HistoryGroupingPolicy`.

---

## 24. System Git architecture

### 24.1 Execution policy

Stellar uses the Git executable installed on the system. The app bundles no Git executable.

Stellar searches in this order.

1. The Git path the user specifies
2. Standard installation paths for the operating system
3. `PATH`

Once it finds Git, Stellar runs `git --version` and checks supported features. If Git is missing, Stellar provides installation instructions. Installation requires user approval.

### 24.2 Porcelain UI

Stellar builds its UI by interpreting Git commands, exit codes, standard output, standard error and machine-readable results.

- Never edit files inside `.git` directly.
- Use only official Git commands, including plumbing commands.
- Use `--porcelain`, `-z` and explicit formats where available.
- Delegate authentication, hooks, filters, worktrees, refs and index semantics to Git.

The project structure must preserve access to every system Git feature through an external terminal, including features without a dedicated UI.

### 24.3 Project trust

A project first opens in restricted mode. Until the user trusts the project, Stellar disables the following features.

- Running system Git inside the repository
- Hooks and filters
- External diff and merge drivers
- The terminal
- MCP and agents
- External commands specified by the project

Once the user trusts the project, Stellar enables normal Git operations. Recording trust in Stellar leaves global Git settings unchanged.

### 24.4 Initial Git UI

The initial UI includes the following operations.

- Status
- Semantic Diff
- Staging and unstaging individual objects and properties
- Commit
- Push
- Semantic conflict resolution

The roadmap includes the following additional operations.

- Branch and switch
- Fetch and pull
- Merge and rebase
- Stash
- Worktree management
- Remote management
- Cherry-pick, revert, reset and restore
- Tag, notes, reflog and bisect
- Interactive rebase and advanced patch operations

All of these operations are available through system Git in an external terminal from the initial release.

### 24.5 Git authentication

- HTTPS uses the system Git credential helper.
- SSH uses the user's SSH agent and Git configuration.
- Git handles integration with macOS Keychain and Windows Credential Manager.
- Stellar must never store tokens, passwords or private keys.

---

## 25. Project creation and remotes

### 25.1 New projects

The user specifies a parent directory and a new folder name.

Stellar performs the following steps.

```text
1. Create the directory.
2. git init -b main
3. Create stellar.yaml, stellar.lock.yaml, .gitignore and .gitattributes.
4. Create the initial project source files.
5. Stage the default files.
6. Create the initial commit.
```

The initial commit uses this message.

```text
New Stellar project initialized
```

If either Git setting, `user.name` or `user.email`, is missing, Stellar asks the user to configure it before committing.

### 25.2 Existing projects

- Open an existing Stellar project folder.
- Clone an existing Stellar repository and open it.
- Git repositories without `stellar.yaml` cannot be converted.

### 25.3 Connecting to GitHub

The initial UI for connecting a new remote supports GitHub only.

- Stellar does not create GitHub repositories.
- Users can connect only by entering the URL of an existing, empty GitHub repository.
- If the remote already has commits, Stellar stops the initial connection and push.
- Clone repositories that already have history.
- The UI offers no force push.
- Use an external terminal to register remotes outside GitHub.
- Stellar's push UI can target any registered remote.

---

## 26. Semantic status, diff and staging

### 26.1 Basis for comparison

Git changes reflect the semantic differences among three snapshots.

```text
HEAD Snapshot
Index Snapshot
Working Tree Snapshot
```

Stellar displays the current state relative to the last commit. Undo/redo events belong to a separate history.

### 26.2 Semantic units

The default identifier combines two fields.

```text
StableId + PropertyPath
```

A diff can show changes such as these.

- Adding, deleting or moving nodes
- Editing properties
- Adding or reordering modifiers
- Changing token values or types
- Changing component properties or slots
- Changing binding paths
- Changing View variant overrides

### 26.3 Staging individual objects and properties

Users can stage just the semantic changes they select.

The following procedure keeps staging safe.

```text
1. Build the Index Snapshot from the current Git index.
2. Apply the selected semantic changes to the Index Snapshot.
3. Validate reference, schema, component and token integrity.
4. Serialize only the affected source files deterministically.
5. Write blobs using system Git.
6. Apply the paths through a temporary index or the official update-index command.
7. Update the actual index on success.
```

Staging must never temporarily modify working tree files. If a partial stage would break referential integrity, block it or require selection of the necessary dependent changes as well.

The Git index is the sole source of truth for staged state. Stellar's UI cache has no independent authority.

---

## 27. Semantic merge and conflicts

### 27.1 Three-way merge by property

```text
Base
Ours
Theirs
```

Stellar compares values by `StableId + PropertyPath`.

Automatic merges

- Changes to different objects
- Changes to different properties of the same object
- Changes that set the same property to the same value
- Independent token changes
- Nonconflicting child insertions

Conflicts

- Different values for the same property
- Deletion versus modification
- Conflicting changes to the position of the same child
- A change to a token's type versus a change to its value
- Deletion of a component property versus a new use of it
- Deletion of a Context or Binding provider versus a new reference to it
- Inconsistent definitions for the same StableId

### 27.2 Conflict resolution UI

- Show Base, Ours, Theirs and the result in a single conflict graph.
- Support selection on a visual canvas and by property.
- Validate the result before writing project files.
- Mark conflicts as resolved with the system Git `add` command.
- Run `merge --continue`, `rebase --continue` and commit in an external terminal or, in the future, through the Git UI.

### 27.3 Save conflicts between windows of the same project

When multiple windows open the same project and a save conflict occurs, a simple dialog lets the user choose the version in the current window or the version on disk. The semantic merge UI does not handle these conflicts.

### 27.4 Merge Composer roadmap

A planned feature will load any two sources A and B and create an independent candidate C.

- Accept a branch, commit, tag, worktree, HEAD, index or working tree as a source.
- Use the merge base when the sources share history.
- Keep C as a virtual snapshot that leaves A and B unchanged.
- After validation, apply C to a new branch, a new worktree or the current work.

---

## 28. Worktrees

Git worktrees are a general Git feature available to users and agents alike.

- Each Stellar window opens one worktree root.
- Stellar supports both a `.git` directory and a gitfile.
- Multiple windows can open different worktrees of the same repository at the same time.
- Each worktree has its own HEAD, index and working tree.
- Stellar uses `git rev-parse` to identify the root, the worktree's Git directory and the common Git directory.
- A dedicated worktree UI is on the roadmap.

A future preset may create a temporary, isolated workspace using standard Git worktree behavior.

### 28.1 Preset to copy the current working state

By default, `git worktree add` creates a new worktree from a commit with an independent index. The planned worktree UI may offer an optional preset that also copies the current working state. Both users and agents could use this preset.

Included by default

- Current HEAD
- Index, including staged changes
- Unstaged changes to tracked files
- Untracked files
- File deletions, executable bits and symbolic links

Excluded by default

- Files excluded by ignore rules
- Git administrative data in `.git`

Ignored files require an explicit allowlist. Stellar warns separately about potentially sensitive files such as `.env`, private keys and certificates. If the index has unmerged entries, Stellar uses the existing semantic conflict resolution process and skips the standard snapshot copy.

---

## 29. Assets and Git LFS

### 29.1 Asset import

By default, Stellar copies imported assets into the project.

- Store assets in `assets/` by ContentHash.
- Deduplicate identical content.
- Optionally record the original external path as provenance.
- Require an explicit `Update from Source` to refresh a copy from its original location outside the project.
- Apply saved changes to the project's catalog and asset references automatically under [§22.5 External file changes](#225-external-file-changes "Review external file changes").
- Keep imports reproducible across clones, worktrees and project moves.

### 29.2 Git LFS

Each project can opt into Git LFS and set its own policy.

- Store ordinary assets in Git by default.
- Recommend LFS when an asset meets the size or file extension criteria.
- Use a system command to check whether Git LFS is installed.
- Obtain user approval before editing `.gitattributes`.
- Never migrate existing Git history automatically.
- Open documents even if LFS objects are missing and flag the missing assets.
- Set default thresholds after benchmarking the repository.

---

## 30. Git-based external libraries

The product must support [reusing designs across projects](design/flow.md#reusing-designs-across-projects "See how projects reuse identity checks and design systems"). The following technical requirements cover components and tokens. How projects reference Flow contracts, screens and assets from a package remains open for further design.

### 30.1 Structure

Component and token libraries are independent Git repositories.

- Declare URLs and version constraints in `stellar.yaml`.
- Pin the exact commit, ContentHash, schema and transitive dependencies in `stellar.lock.yaml`.
- Download libraries to a per-user cache shared across projects outside the project folder.
- Share the same version across projects.
- Load libraries as read-only.
- Use the cache offline.
- Allow overrides with a local path or worktree for local development.

### 30.2 Editing policy

Consuming projects leave the library source unchanged.

- Allow overrides only for public properties.
- Edit the source in the library repository or its worktree.
- After committing, update the dependency in the consuming project.
- Reapply existing overrides by StableId during the update.
- Omit the option to fork or copy the library into the current project by default.

### 30.3 Loading multiple versions at once

A project can load multiple versions of the same LibraryId simultaneously.

The reference key has four parts.

```text
DependencyInstanceId + LibraryId + ResolvedCommit + ResourceStableId
```

- Isolate versions from one another.
- Deduplicate identical content in the shared cache.
- Record each version and its dependency path in the lockfile.
- When multiple versions are in use, warn about storage costs, token mismatches and component compatibility.
- Never consolidate versions automatically.

---

## 31. MCP and external agent roadmap

> [Initial connection requirements](roadmap/acceptance.md#policy "Shared task skills and permissions by connection") cover installed CLI sessions and external MCP clients. Direct API key connections require separate review.

### 31.1 AI product boundaries

Stellar provides sessions and design tools for in-app collaboration. The connected CLI runs the agent loop and calls the model.

- No model provider API
- No agent loop
- No prompt management
- No model selection, billing or authentication

External CLIs such as Claude Code and Codex can run in Stellar's built-in terminal or an external terminal.

The built-in agent panel ([L3 built-in agents](adr/ADR-0005-agent-tool-layers.md#4-l3-내장-에이전트 "Read the decision on built-in agents") in [§31.7 Three-layer tool architecture](#317-three-layer-tool-architecture "Review three-layer tool architecture")) starts a provider's official CLI as a subprocess. The user installs the CLI and signs in independently. The CLI runs the agent loop and calls the model. The agent runtime remains outside Stellar's scope as defined in [§4.3 scope exclusions](#43-permanent-non-goals-and-features-excluded-from-the-core "Review permanent non-goals and features excluded from the core"). [Section 31.8 on subscription CLIs](#318-conditions-for-launching-subscription-clis "Review conditions for launching subscription CLIs") defines the launch conditions and [ADR-0005 §4 built-in agents](adr/ADR-0005-agent-tool-layers.md#4-l3-내장-에이전트 "Read the decision on built-in agents") details the boundaries.

In-app sessions and external MCP clients share inputs, results, diagnostics and permission requirements for the same design operation. List capabilities for each connection and recheck permissions and the target revision at call time. Session guidance and the external entry skill refer to the same definitions. Stellar grants permissions independently of skill text and model output. Apply the [feature update criteria](roadmap/acceptance.md#feature-updates "What to synchronize when a feature is added, changed or removed").

### 31.2 MCP's role

Stellar provides an MCP server only. It does not implement an MCP client.

Examples of resources

- Project structure
- Current document and selection
- Components and instances
- Tokens and bindings
- Target Profile
- Git status
- Read-only document snapshots

Typical tool operations

- Inspect document structure
- Generate a semantic diff
- Validate commands
- Declare edit targets and request locks
- Apply approved commands
- Request a render preview

The bridge connects the client to one of two backends.

```text
MCP client (external CLI or subscription CLI hosted by the app)
  ↕ stdio
stellar-mcp
  ├─ headless read backend: stellar-ops in-process (no app)
  └─ attached backend: authenticated local IPC ↔ Running Stellar app
```

- Open no network ports.
- Run a separate bridge process for each agent.
- The Stellar app has final authority over project trust and permissions.
- Fix the backend at session start.
- The headless read backend supports only reads, validation and dry runs for one trusted project specified by launch arguments. It lists no write tools (product owner decision, 2026-11-14).
- All writes go through the attached backend, the app's locking and approval mechanisms, and the Document Thread.
- External client sessions release permissions and locks when the bridge exits. App-initiated sessions follow [the lifetime rules in §31.5](#315-completion-interruption-and-user-initiated-reverts "Review completion, interruption and user-initiated reverts").

### 31.3 MCP permissions

Stellar grants each permission independently.

- Read
- Propose changes
- Apply changes
- Run terminal commands
- Delete files
- Git commit
- Git push

Document editing permissions are separate from Git and terminal permissions.

- Connections to the app require first-connection approval even for reads in trusted projects. For built-in sessions launched by the app, Stellar records the session start confirmation as first-connection approval.
- The headless read backend running without the app is an exception. It allows reads, validation and dry runs without approval for one trusted project specified by launch arguments. It rejects all tools for untrusted projects.
- The agent mode defines the maximum combination of read, propose and apply permissions. [ADR-0005 §4.5 panel and approval policy](adr/ADR-0005-agent-tool-layers.md#45-패널과-승인의-정책-경계 "Read the decision on panel and approval policy") defines these modes.
- The built-in session catalog excludes terminal execution and file deletion. Git commit and push each require separate confirmation.

### 31.4 Agent commands use the standard editing model

Agent edits through MCP use the same document model as ordinary edits.

```text
Agent declares target nodes
→ User approves scope
→ Exclusive subtree lease
→ Batch approval or application within scope, depending on proposal and application permissions
→ Normal Stellar Commands apply live
→ Complete or session end
→ Completion: one history group / Session end: keep applied changes in one 'Interrupted' history group
→ Show attribution for applied changes and allow the user to revert them
```

- Lock the target nodes and all descendants exclusively.
- Block editing of locked subtrees across all windows and processes for the same project.
- Allow users to read and select locked nodes.
- Block operations on ancestors that would delete or move a locked subtree.
- Use separate object locks for global resources such as tokens and component definitions.
- Include newly created descendants in the lock.
- Keep locks out of project data and Git.
- Treat separate worktrees as independent projects with independent locks.

### 31.5 Completion, interruption and user-initiated reverts

Normal completion

- Finalize the entire operation as one Undo entry.
- Release locks.

A session ends when the user stops it, an external client disconnects from MCP, the CLI process exits, the reconnection grace period expires, the agent crashes, trust is revoked, an external change overlaps the locked scope or the user releases the lock.

- Keep app-initiated sessions alive during the reconnection grace period after the bridge disconnects. End the session when that period expires ([ADR-0005 §4.2 session lifetime and termination](adr/ADR-0005-agent-tool-layers.md#42-세션-수명-종료와-사용자-되돌리기 "Read the decision on session lifetime and termination")).
- Do not roll back automatically.
- Finish any transaction in progress by applying all of it or none of it.
- Keep changes already applied and finalize them as one Undo entry marked 'Interrupted'.
- Retain agent attribution for applied changes.
- Release locks and session permissions immediately.
- Reject unapplied proposals and pending approval requests.
- Record only the session ID, duration and error code in diagnostics. Exclude content.

User-initiated reverts

- The user initiates a revert for one change (an approved batch) or a whole session.
- A revert is a normal user command that creates one Undo entry and can itself be undone.
- List conflicts such as properties edited after the agent's change or new children under nodes the agent created. Never overwrite conflicts automatically. Restore only the items the user selects.
- A revert preview leaves the document state unchanged.
- Block items that overlap another active lock.

Attribution

- Show attribution in the Layers panel, inspector, optional canvas overlay and agent panel.
- Choosing 'Keep' clears only the marker and leaves the document unchanged.
- Store markers only in window session memory. Exclude them from project files, Git, recovery snapshots and diagnostics.
- Closing the window clears the markers and keeps the changes.
- Agents cannot clear attribution or initiate reverts.

When an external file change overlaps a lock, Stellar follows this sequence.

1. End the agent session as described above.
2. Treat applied agent edits as local changes and retain their attribution.
3. Reconcile external changes under [§22.5 External file changes](#225-external-file-changes "Review external file changes") and route semantic conflicts to the semantic conflict resolution process.

Multiple agents may edit concurrently only in separate subtrees where neither is an ancestor of the other.

### 31.6 Direct file edits

When a CLI agent edits files directly without MCP, Stellar handles those edits as ordinary external file changes in the worktree. Agent-specific features do not apply.

App-hosted sessions have no such bypass. Document changes go exclusively through Stellar MCP tools, and the session leaves no artifacts in the working tree ([ADR-0005 §4.3 subscription CLI requirements](adr/ADR-0005-agent-tool-layers.md#43-구독-cli-실행-요구사항 "Read the decision on subscription CLI requirements")). A CLI launched directly from the terminal and an intentional user-initiated `stellar` write are external writes outside the attribution and approval mechanisms. [Section 22.5 on external file changes](#225-external-file-changes "Review external file changes") applies.

### 31.7 Three-layer tool architecture

| Layer | Components | Role | Running app required |
|---|---|---|---|
| [L1 file tools](adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Read the decision on the standalone CLI") | `stellar` command (package `stellar-cli`), `stellar-ops` | Headless file tools independent of AI. Use core crates to inspect, validate and edit projects. | No |
| [L2 MCP bridge](adr/ADR-0005-agent-tool-layers.md#3-l2-stellar-mcp "Read the decision on the MCP bridge") | `stellar-mcp`, `stellar-agent-protocol` | Adapter that exposes the [L1 file tools](adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Read the decision on the standalone CLI") library as MCP tools and resources | Optional for reads, required for writes |
| [L3 built-in agents](adr/ADR-0005-agent-tool-layers.md#4-l3-내장-에이전트 "Read the decision on built-in agents") | Built-in agent panel, `stellar-agent-host` | Hosts the user's subscription CLI and connects it to [L2 MCP bridge](adr/ADR-0005-agent-tool-layers.md#3-l2-stellar-mcp "Read the decision on the MCP bridge") | The app itself |

- Lower layers must never depend on higher layers. Checks for direct dependencies and transitive reachability in the crate graph enforce this rule.
- [L1 file tools](adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Read the decision on the standalone CLI") has no commands or dependencies for AI, MCP, models or agents.
- The `stellar-mcp-core` library (`crates/mcp-core`) contains the [L2 MCP bridge](adr/ADR-0005-agent-tool-layers.md#3-l2-stellar-mcp "Read the decision on the MCP bridge") logic. The `tools/stellar-mcp` executable (named `stellar-mcp`) contains only the entry point ([ADR-0005 §3 MCP bridge](adr/ADR-0005-agent-tool-layers.md#3-l2-stellar-mcp "Read the decision on MCP bridge")).
- The user-facing command is `stellar`. If the install location on the user's shell PATH already contains another program's `stellar` file, keep it intact and install the command as `stellar-cli` only in that case. Stellar's own symlink does not count as a conflict ([ADR-0005 §2 standalone CLI](adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "Read the decision on the standalone CLI")). At first launch, the macOS app offers to install the command on the user's shell PATH and proceeds only with consent (product owner decision, 2026-11-14). [Task group XXIV.5 on command installation](PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv5-macos-번들-배포와-stellar-명령-설치 "Review macOS packaging and command installation tasks") defines the install location and safety conditions under [§37 Security boundaries](#37-security-boundaries "Review security boundaries").

### 31.8 Conditions for launching subscription CLIs

- Launch only unmodified official provider CLIs that users have installed and signed in to themselves. Use only interfaces the provider documents for noninteractive, programmatic use.
- Authentication, credentials, model calls and usage remain entirely between the CLI and its provider ([§37.3 Credentials](#373-credentials "Review credentials"), product owner decision, 2026-11-14).
- Start a session only at the user's explicit request.
- If the provider's official documentation and terms do not clearly permit this use, keep the CLI available only through the built-in terminal and disable its use as a built-in agent.

### 31.9 Output display

- Built-in sessions offer a chat view by default and an alternative raw output view (product owner decision, 2026-11-14).
- The chat view cannot establish document state or approval outcomes. Any displayed effects on the document must match Stellar's approval and attribution records under [§31.3 MCP permissions](#313-mcp-permissions "Review MCP permissions"), [§31.4 editing commands](#314-agent-commands-use-the-standard-editing-model "Review agent commands use the standard editing model") and [§31.5 session lifetime and reverts](#315-completion-interruption-and-user-initiated-reverts "Review completion, interruption and user-initiated reverts").
- The read-only raw view shows unmodified CLI output without interpreting control characters or emulating a terminal.
- Decoding provider output serves display only and stays within `stellar-agent-host`. Decoded output cannot trigger commands, document changes or approval responses (product owner decision, 2026-11-14).
- Decoding fails closed (product owner decision, 2026-11-14). [ADR-0005 §4.4 output display](adr/ADR-0005-agent-tool-layers.md#44-출력-표시 "Read the decision on output display") and the implementation task reports define the details.
- The terminal path ([§32 built-in terminal](#32-built-in-terminal-roadmap "Review built-in terminal roadmap")) has no provider-specific output parsers.
- Keep transcripts and raw output only in session memory. Exclude them from diagnostics, telemetry and recovery snapshots.

---

## 32. Built-in terminal roadmap

- POSIX PTY and the user's default shell on macOS
- ConPTY and PowerShell by default on Windows
- Multiple sessions per project window
- Profiles for the shell, environment variables, startup commands and working directory
- Sessions tied to the project root or a specific worktree
- A distinction between ordinary sessions and external agent sessions
- No execution until the project is trusted
- Process termination when the window closes
- No session restoration initially

The terminal hosts the operating system shell and leaves Git and AI logic to the respective tools.

---

## 33. Plugin roadmap

### 33.1 Execution model

The design provides two execution tiers.

1. Standard plugins run in a sandbox.
2. Long-running or highly privileged plugins run in separate processes.

Stellar does not load arbitrary native libraries directly into the app process.

### 33.2 UI technologies

- HTML
- CSS
- JavaScript or TypeScript
- Rust → WebAssembly for performance-critical computation
- WKWebView on macOS
- WebView2 on Windows

JS and WASM interact directly in the same WebView environment. Ordinary JS→WASM calls bypass Stellar Host IPC.

To avoid bottlenecks, follow these rules.

- Avoid fine-grained JS↔WASM round trips per object or property.
- Batch calls.
- Use `TypedArray` and `WebAssembly.Memory`.
- Minimize repeated serialization of strings and nested objects.
- Handle the DOM in JS and computation in WASM.
- Assign clear ownership of state to either JS or WASM.

### 33.3 Host RPC

Communication with the Stellar Host uses asynchronous, versioned RPC with permission checks.

- Batch multiple commands and queries in one request.
- Send a projection or snapshot in place of the entire document.
- Use binary buffers or streams for large payloads.
- Keep high-frequency pointer events off the Host RPC path.
- Generate TypeScript and Rust bindings from the IDL.

### 33.4 Real-time collaboration plugins

Third-party plugins can use the following extension points.

- Document snapshot reads
- Semantic diff
- Application of validated commands
- Session state for selections, cursors and viewports
- Network access
- External services and processes

Standard Stellar documents must open normally even when plugin data is absent. Store plugin-specific data in a separate namespace.

---

## 34. Export roadmap

Export is planned for a future release and is outside the initial release scope.

Planned formats

- PNG
- SVG

Excluded formats

- PDF

SVG export policy

- Convert all text to paths.
- Exclude font files and editable text objects.
- Rasterize only the smallest subtrees that SVG cannot represent accurately.
- Keep the remaining content as vectors.
- Extend raster boundaries to cover dependencies on blending, filters and transparency.
- Warn users about rasterized regions.

---

## 35. File format publication roadmap

The long-term goal is to maintain a public specification for these parts of the format.

- YAML manifests
- StableId and reference rules
- Chunk and generation structure
- Type system
- Component, Binding and Variant models
- Semantic diff and merge rules
- Conformance test fixtures

The specification will remain unpublished initially.

Prerequisites for publication

- A stable format versioning policy
- A verified migration system
- Deterministic serialization tests
- A security review
- Cross-validation using at least 2 independent implementations or the official parser and validator
- Conformance CI comparing the implementation with the public specification

Internal implementation details and caches of the official app may remain outside the specification after publication.

---

## 36. Schema and compatibility

Each project records the following versions.

- `format_version`
- `schema_version`
- `minimum_reader_version`
- `minimum_writer_version`

Migration and compatibility policy

- The latest app migrates older projects deterministically.
- Migrations are atomic.
- A failed migration must leave the original unchanged.
- Older apps may open projects read-only when safe.
- Older apps must never edit newer schemas.
- Never downgrade automatically.
- Migration results remain as working tree changes.
- Never commit automatically.

---

## 37. Security boundaries

### 37.1 Untrusted projects

- Restrict Git execution.
- Restrict hooks, filters and external drivers.
- Restrict terminal, MCP and agent access.
- Limit exposure of linked external content to privileged tools.
- Restrict executables specified by the project.

### 37.2 Parsers

- Restricted YAML syntax
- Chunk length, reference and hash validation
- Depth and count limits
- Cycle detection for references
- Optional worker isolation
- Mandatory fuzzing

### 37.3 Credentials

- Delegate Git credential handling and SSH to the system Git installation.
- Stellar has no secret store of its own.
- Each subscription CLI stores its own credentials. Stellar never opens the CLI's credential store.
- Grant plugin and MCP permissions per session with least privilege.

---

## 38. Performance and quality verification

### 38.1 Deterministic performance gates

Replay fixed input logs against fixed projects.

Scenarios

- Pan and zoom
- Drag, resize and rotate
- Selection and hover
- Text editing
- Token propagation
- Nested component updates
- View Variant changes
- Undo and redo
- Cold and warm caches

Measure CPU and GPU stages separately on the macOS and Windows reference devices. A release must meet the p50, p95 and p99 targets and the 10 ms upper bound.

### 38.2 Required test layers

- Document model unit tests
- Property-based tests for commands and their inverses
- Deterministic serialization tests
- Migration golden tests
- Semantic diff and merge fixtures
- Git index and partial staging integration tests
- Cross-platform layout conformance
- Metal and D3D12 image comparisons
- Font shaping and line break fixtures
- Fault injection for file corruption and interrupted saves
- Recovery snapshot tests
- YAML and binary parser fuzzing
- Large-document stress tests

### 38.3 Regression tracking

CI retains performance trends, rendering differences and the first commit that introduced each regression. Manual checks of perceived responsiveness supplement these measurements.

---

## 39. Telemetry and diagnostics

By default, Stellar stores diagnostics locally only.

Only the following data may be sent with the user's explicit consent.

- De-identified performance metrics
- App crash information
- Renderer error codes
- Failure counts by feature

Never collect the following.

- Project contents
- Text
- Layer or token names
- File paths
- Git URLs, branch information or commit information
- Terminal input or output
- MCP or agent input or output

Users can inspect data queued for transmission, manually export a diagnostics bundle and withdraw consent.

---

## 40. Distribution and updates

### 40.1 macOS

- Developer ID signing
- Notarization
- Direct distribution
- No Mac App Store distribution initially

### 40.2 Windows

- Code-signed MSIX
- Direct distribution
- No Microsoft Store distribution initially

### 40.3 Channels

- Stable
- Beta

### 40.4 Updates

- Check for updates in the background.
- Require user approval before downloading and installing.
- Never force an open project to close.
- Check minimum OS requirements and compatibility.
- Migrate schemas when opening a project. App updates leave project schemas unchanged.

---

## 41. Initial release acceptance criteria

The initial release must meet at least the following requirements.

### Platforms

- macOS 26 arm64
- Windows 11 x64
- Native installation, signing and updates

### Performance

- Pass the interaction performance gates on reference hardware at the specified document sizes.
- Meet the 10 ms upper bound for controllable interactions.
- Evict cache entries progressively under memory pressure without crashing.

### Documents

- StableId-based model
- Deterministic layout, text and expression evaluation
- Frame, Fragment, Shape, Path, Text, Image and ComponentInstance
- Control contracts for Button, TextInput, Modal and List
- Component Property, Slot, Binding and View Variant
- Accessibility semantics tree

### Storage

- Open project folders
- YAML manifest and lockfile
- Generation-based atomic saves
- Deferred autosave
- Recovery snapshots
- Recovery from a valid generation in case of corruption

### Git

- System Git detection
- Project initialization and cloning
- `main` branch and initial commit
- Status and semantic diff
- Staging and unstaging by object and property
- Commit and push
- Connection to an existing empty GitHub remote
- Semantic conflict resolution

### Libraries

- Git dependency declaration and locking
- Shared external cache
- Read-only loading
- Simultaneous loading of multiple versions with warnings

---

## 42. Implementation decisions pending validation

Implementation validation will settle the following details without changing the product direction.

1. Minimum supported system Git version
2. Autosave debounce interval
3. Target chunk size and thresholds for splitting and merging
4. Final ContentHash algorithm and file extensions
5. OrderKey algorithm
6. GPU image comparison tolerance
7. Default CPU and GPU cache budget formulas
8. Default Git LFS thresholds for size and file extensions
9. Recovery snapshot frequency and retention
10. External library cache garbage collection policy
11. Shader languages and shared code generation strategy for Metal and D3D12
12. Font rasterization and hinting policy
13. Color conversion library and scope of ICC support
14. FFI code generation tools and ABI versioning rules
15. Timing of the first stable public file format version

These decisions will use benchmark results validated against representative projects and fault injection tests.

---

## 43. Architecture summary

```text
Native macOS App              Native Windows App
AppKit + SwiftUI              WinUI 3 + C++/WinRT
        \                         /
         \ Stable C ABI / Bindings
          \                     /
             Rust Shared Core
             ├─ Document / Command / History
             ├─ Token / Expression / Binding
             ├─ Component / View Variant / State
             ├─ Deterministic Layout
             ├─ HarfBuzz Text
             ├─ Immutable Scene Snapshot
             ├─ Semantic Diff / Merge
             ├─ Generation-based Project Store
             └─ System Git Porcelain
                    │
          ┌─────────┴─────────┐
          │                   │
      Metal Backend       D3D12 Backend

Project Folder = Git Worktree Root
├─ stellar.yaml
├─ stellar.lock.yaml
├─ design/**/*.stellar.yaml
├─ content-addressed assets
├─ .stellar/cache/chunks/ (local, Git-ignored)
└─ real .git directory or gitfile
```

Beyond the native shell, Stellar stands out for how these features work together.

1. An incremental core targeting logical display updates within 10 ms
2. Deterministic documents, text and layout across platforms
3. Real project folders and Git repositories
4. Object- and property-level staging and semantic conflict resolution
5. Explicit component boundaries and GUI automation for bindings
6. A shared UI model extensible to platform capabilities and code generation
7. MCP and plugin extension boundaries that keep external tools decoupled from the core
