# Stellar product acceptance criteria and work plan

**English** · [한국어](product-plan.ko.md "한국어 제품 완성 기준과 작업 계획")

Stellar is an editor for designing product experiences. **The specification defines what a design expresses and how its parts reference one another. The editor uses those definitions to help people create, navigate, revise and inspect the design.** Designers should be able to define a user journey before any screens exist. Agents should be able to read the evidence in the saved design even when the editor is closed.

Ordinary editing and saving should produce a conforming source. A valid source written outside Stellar should open and remain editable in the same way, with no separate registration or conversion step. The specification defines how to express where someone returns after cancelling verification. Each product's designer chooses the destination and wording.

This plan applies the [design process](flow.md#design-process "Three ways to start, from discovery to comparing expectations") to work in Stellar. The [review of 57 unmerged drafts](../roadmap/draft-review.md#summary "Reuse decisions and gaps for the existing implementation drafts") separates reusable work from changes needed for this process. The criteria below describe what designers should be able to do. They remain to be verified.

<a id="acceptance"></a>

## What designers must be able to do

Consider [four paths through PASS verification](../roadmap/acceptance.md#example "Success, cancellation and retry during sign-up, and cancellation during account recovery"). Use fictitious entries. Designers can start in any mode. This review begins before they know what to reuse. A designer who already knows the verification contract can define the Flow directly and review the same four paths.

| What the designer does | Observable result |
| --- | --- |
| [Write a Scenario](../roadmap/editor.md#unit-3b-5 "Start with a concrete experience before screens or reuse decisions") for successful sign-up. Add expiry with retry and cancellation during sign-up, then cancellation during account recovery. | Each case records who starts where, what they see, choose and expect, in order. Save and reopen before drawing screens. The expiry wording can stay open. |
| [Overlay sign-up Scenarios](../roadmap/editor.md#unit-3b-6 "Identify shared steps, branches and repeated visits for one task") in User Flow. | The shared beginning appears once. Success leads to the next step, cancellation returns with entries intact, and expiry offers another attempt. Account recovery stays separate. |
| [Extract verification](../roadmap/editor.md#unit-3b-7 "Replace a shared sequence with calls without changing the experience") and define its inputs, outcomes and hidden steps. | Both tasks call the same Flow. Cancelling account recovery verification returns to account lookup. Undo and redo the extraction as one edit. Both callers and the shared definition reopen together. |
| Focus on a sign-up step from its Feature page, connect screens one at a time and design the input component. | Return to the same visit after editing. Review keyboard navigation, reading order and the different states of the same form. |
| Edit the message on the second visit in Scenario, then switch to User Flow and Flow. | The same call and branch stay selected. Only the cancellation message changes. Shared verification and account recovery stay intact. One undo in any mode reverses the same edit. |
| Deliberately clear entries after cancellation, reopen and [compare with the original Scenario](../roadmap/editor.md#unit-3c-4 "Detect a changed return state without overwriting the expectation"). | The first difference points to the second visit and its branch. The saved expectation still calls for retained entries. Undo restores agreement. A missing step or broken link remains visible for review. |
| Find and edit the definitions and uses of a shared input component and brand assets. | The designer can distinguish shared changes from screen-specific overrides. References survive renames and moves. Before replacing an asset, the designer can see which interactions would be lost. |
| Use a verification Flow and a design system from other projects as packages. | Reopening with the same versions reproduces the experience. Before an upgrade, the designer can identify affected calls, overrides and broken references. |
| Work with a colleague editing the expiry path and an agent editing the cancellation path. | Git lets the team review the changes independently and merge them. If two edits disagree on the same outcome, the designer can examine the evidence for each and choose. Saved external changes appear in the open view. |
| Reopen the project in a fresh working tree and ask an agent what happens after cancellation. | The designer and agent identify the same caller, return screen, input retention, package version and open decisions. Neither depends on earlier conversations or a local cache. |

In this example, designers decide what people see while waiting for verification. The implementation team defines the verification API, database structure and rules for applying policies. Feasibility depends on whether supported properties, layouts and interactions retain their meaning on the target platform.

## Responsibilities of the specification, engine and editor

```mermaid
flowchart TB
    accTitle: Stellar design sources and editing tools
    accDescr: The specification governs the Git project and the shared engine. The editor, CLI and agents use that engine. External tools can edit saved files directly.
    S["Product design specification · identity, relationships, behavior, compatibility"] --> F["Git project · design sources, assets, lockfile"]
    S --> E["Shared interpretation and editing · validation, references, values, paths, changes"]
    F <-->|"Read and save"| E
    E <-->|"Edit the same definitions"| U["Stellar · Flow, User Flow, Scenario, screens"]
    E <-->|"Inspect, propose and apply changes"| A["CLI, MCP, connected agents"]
    E --> D["Preview, accessibility, change comparison, machine-readable handoff"]
    X["External editors and Git"] <-->|"File changes"| F
```

| Area | Working principle |
| --- | --- |
| Design specification | Define Features, Flows, Actions, calls, outcomes, screens, states and public scope through examples and counterexamples. Distinguish open design decisions, invalid references and unsupported versions. The same question must yield the same answer regardless of storage location. |
| Storage | Keep YAML readable. Store each component definition in its own file and evaluate the same approach for Flows first. Reference shared definitions by StableId. Save [original expectations](../roadmap/engine.md#unit-2a-5 "Preserve intended paths separately from computed paths") alongside the design. Keep per-mode copies, computed paths, selection, zoom and local chunks out of Git. Derive JSON or YAML handoffs from the same source. |
| Shared engine | Distinguish a definition, a call site, a visit and a screen placement. [Trace visible steps](../roadmap/engine.md#unit-2b-4 "Follow the selected path across calls and screenless steps") from current Flows without filling gaps from expectations. Retain the calls, conditions, tokens and overrides behind the result. Use the same result for the canvas, hit testing, preview, CLI and MCP. |
| Editor | Let designers navigate to definitions, find uses, rename items, locate problems, preview changes and undo edits on design objects. Screen design will determine where these controls belong. |
| Collaboration | Distinguish direct writes to disk from the permissions granted to an attached session. Agents use the shared validation and editing commands. File contents alone cannot establish authorship. |

The first deliverable for the specification is **a sample project and expected user paths that people can read and verify outside the app**. Publishing a stable file format requires a separate assessment against the compatibility, security and conformance requirements in [File format publication criteria (§35)](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#35-file-format-publication-roadmap "Open File format publication criteria (§35)").

## Current implementation and gaps

The baseline review compared [main at `58976e04`](https://github.com/taeyoon0137/project-stellar/commit/58976e0494892bacbbf9019d1a6015963d0dbff8 "Source revision examined on 2026-12-16") with the design documents on 2026-12-16. The table below records that review. The [task ledger](../../planning/task-status.yaml "Technical task records") and [implementation plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md "Technical implementation tasks") agreed on all 1,160 rows. Of these, 814 had verification records, 218 were partially complete, 73 had yet to start and 55 were blocked. These counts do not establish support for the three editing modes.

| Area | Existing foundation | Gaps and impact |
| --- | --- | --- |
| <a id="gap-source"></a>Specification and storage | [Text sources](../spec/text-source-v4.md "Open Text sources"), a [save journal and cache](../../crates/project/src/document_io/session.rs "View source for save journal and cache — session.rs") and [format conformance examples](../spec/conformance/README.md "Open format conformance examples") exist. | The [project reader](../../crates/project/src/document_io/source_v4/project.rs "View source for project reader — project.rs") accepts only known paths. Source definitions and compatibility rules for Flows, calls and outcomes are missing. Adding a new YAML file alone would cause the reader to reject it. |
| <a id="gap-readers"></a>Tool compatibility | The [component reader](../../crates/project/src/document_io/component_source.rs "View source for component reader — component_source.rs") accepts children such as Text and Image under a Frame. | The [detail query](../../crates/ops/src/component_source.rs "View source for detail query — component_source.rs") requires the children to be Frames too. This prevents the CLI and [headless MCP](../../crates/mcp-core/src/headless/components.rs "View source for headless MCP — components.rs") from inspecting mixed components in the same file. Ordinary document saves and writes to shared definitions also need distinct paths. |
| Flow and the three modes | The repository includes [Views and pages](../../crates/document/src/definitions.rs "View source for Views and pages — definitions.rs"), [reusable placements](../../crates/document/src/view_variant/presentation.rs "View source for reusable placements — presentation.rs") and a [prototype graph](../../crates/prototype/src/graph.rs "View source for prototype graph — graph.rs"). | [Preview](../../crates/prototype/src/presentation.rs "View source for Preview — presentation.rs") fixes the conditions for a single View. Placement IDs last for one session. The editor cannot trace a call's lifetime and repeated visits back to the source of the branch being edited. |
| Screens and editing | The editing core includes [nodes](../../crates/document/src/records.rs "View source for nodes — records.rs"), [component interfaces](../../crates/project/src/document_io/source_v4/interface.rs "View source for component interfaces — interface.rs"), [controls](../../crates/document/src/control/mod.rs "View source for controls — mod.rs") and an [accessibility model](../../crates/accessibility/src/lib.rs "View source for accessibility model — lib.rs"). | Screen roles and states need links to View Actions. The [macOS app](../../apps/macos/Stellar/AppDelegate.swift "View source for macOS app — AppDelegate.swift") opens an empty window under [Shell reset (ADR-0098)](../adr/ADR-0098-shell-ui-reset.md "Open Shell reset (ADR-0098)"). Earlier shell verification cannot establish the current editing experience. |
| <a id="gap-results"></a>Resolving the final screen | The repository includes [CSS property mappings](property_model.md "Open CSS property mappings"), [layout results](../../crates/runtime/src/canvas/scene_layout.rs "View source for layout results — scene_layout.rs") and [binding persistence](../adr/ADR-0162-node-binding-persistence.md "Open binding persistence"). | An older drawing path remains. [Scene conversion](../../crates/scene/src/document.rs "View source for Scene conversion — document.rs") applies View Variant visibility changes and counts other property, structure and slot changes as unapplied. The visible result can differ from the saved values. |
| Values, tokens and assets | The repository includes [typed values](../../crates/core-types/src/typed_value.rs "View source for typed values — typed_value.rs"), [tokens](../../crates/bindings/src/token.rs "View source for tokens — token.rs"), [asset IDs and content hashes](../../crates/assets/src/catalog.rs "View source for asset IDs and content hashes — catalog.rs"), Path and Image. | The [import policy](../../config/asset-import.yaml "Open import policy") distinguishes images, including SVG, from fonts. Storing audio and video as generic binary files leaves playback unaddressed. Folder management, registering inline vectors, preserving interactions on replacement and retaining unused assets still need to work together. |
| Platform support | [Web structure](../../crates/codegen/src/web/structure.rs "View source for Web structure — structure.rs") and platform-specific conversion paths exist. | Some [SwiftUI](../../crates/codegen/src/apple/swiftui.rs "View source for SwiftUI — swiftui.rs") and [Compose](../../crates/codegen/src/android/compose.rs "View source for Compose — compose.rs") paths cannot pass through general image sources. Designers need to distinguish full support, approximations and lost behavior. |
| Packages | The engine handles [external references](../../crates/dependencies/src/external_ref.rs "View source for external references — external_ref.rs") and [resources at locked versions](../../crates/dependencies/src/library_snapshot.rs "View source for resources at locked versions — library_snapshot.rs"). | Exports cover only components and tokens, and the [export index builder](../../crates/project/src/library_exports.rs "View source for export index builder — library_exports.rs") leaves reference lists empty. The engine must also trace Flows, screens, assets and the definitions they depend on. |
| <a id="gap-recovery"></a>Git and recovery | The repository supports [partial staging](../../crates/ops/src/git/companion.rs "View source for partial staging — companion.rs"), [merging](../../crates/ops/src/merge_text.rs "View source for merging — merge_text.rs") and [recovery](../../crates/runtime/src/app/recovery.rs "View source for recovery — recovery.rs"). | The [comparison model](../../crates/semantic-diff/src/snapshot.rs "View source for comparison model — snapshot.rs") omits Flows, Actions and calls. Recovery after an interrupted multi-file edit must restore screens, paths and shared definitions together. This needs verification. |
| External changes | [File watching](../../crates/runtime/src/app/autosave/external.rs "View source for File watching — external.rs") and [per-window comparison](../../crates/runtime/src/window_session.rs "View source for per-window comparison — window_session.rs") exist. | A full queue risks losing the last change. An update confined to shared definitions can apply without a change list, leaving no guarantee that the editor can indicate affected uses. |
| <a id="gap-agents"></a>Agents | The [MCP server](../../crates/mcp-core/src/server.rs "View source for MCP server — server.rs") distinguishes headless queries from app connections. | The [attached tools](../../crates/mcp-core/src/attached.rs "View source for attached tools — attached.rs") cover three operations, starting an edit, proposing changes and finishing the edit. Reading the selection, checking evidence, [approving and undoing changes in the app](../task-reports/XXIX.3.1.md "Open approving and undoing changes in the app"), and handing off a design remain disconnected. |
| Performance | [Core replay](../../tools/xtask/src/replay/runner.rs "View source for Core replay — runner.rs") and per-stage measurements exist. | Core replay records [GPU submission (T5)](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#61-measurement-interval "Scheduling presentation after command submission") as equal to [render graph update (T4)](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#61-measurement-interval "Last stage measured in core replay") because it has no GPU submission. Measurements must cover the interval from input receipt in the app to scheduling presentation. |

## Work sequence and acceptance criteria

The [product roadmap](../roadmap/README.md#dependencies "Prerequisites, evidence and first actions for each task") uses the same task identifiers. The [implementation map](../roadmap/implementation.md#new "Technical work and gaps for each product task") links them to the existing WBS while preserving its recorded statuses. Assess [hands-on review, initial release and product acceptance](../roadmap/acceptance.md "Product criteria and current release policy") separately.

[Stage 1 · Specification and engine review](#stage-1 "Review the specification and existing engine in parallel") → [Stage 2 · Shared engine](#stage-2 "Make designs readable and editable outside the app") → [Stage 3 · Editor review](#stage-3 "Let a designer complete a task in the editor") → [Stage 4 · Reuse and collaboration](#stage-4 "Bring reuse and collaboration into everyday editing") → [Stage 5 · Performance and acceptance](#stage-5 "Performance and final acceptance")

<a id="stage-1"></a>

### 1. Review the specification and existing engine in parallel

| Task | Deliverable | Criteria for advancing |
| --- | --- | --- |
| <a id="task-1a"></a>[1A. Draft the design specification](flow.md#definitions-from-flow "Define Flows, calls and outcomes") | [Mapping to the original Flow definitions](flow.md#definitions-from-flow "Open Mapping to the original Flow definitions"), terminology, relationships, lifetimes, public scope, and examples of valid, undecided and invalid designs with expected paths | Sign-up and recovery share verification with distinct returns. Trace repeated Completion, Cancellation, Crash and propagated Failures. Use the [payment and Journal cases](flow.md#examples "Distinguish visible paths, Invocation and Handoff") to check who receives each result, which Actions stay Live and where Back leads. |
| <a id="task-1b"></a>[1B. Compare outstanding changes](#branches "Compare changes across the four outstanding branches") | A list of what to keep, revise or exclude where [the four outstanding branches](#branches "Compare the four changes with the integration branch") overlap with the integration branch | Compare read, save, recovery and query results for each change. Defer any change that loses source data or silently alters meaning. |
| <a id="task-1c"></a>[1C. Compatibility baseline](#gap-readers "Compare component reads across tools") | A shared example with a component containing Text, Image, nested instances and public properties, plus a View, tokens and assets | Read the same source through the parser, CLI and MCP. Reproduce rejections, omissions and differences in values, and locate the paths that need work. Start fixes alongside [2A Flow sources](#task-2a "Save and reopen Flows and references before screens exist") and assess them in [2D Navigation and handoff](#task-2d "Find uses and share evidence with other tools"). |
| <a id="task-1d"></a>[1D. Define the measurement baseline](#stage-5 "Define comparable performance measurements") | A list of measurements to repeat, specifying the build, hardware, document size, interval measured and cache conditions | Distinguish measurements taken with different methods. Compare speed only after full and incremental computation yield the same result for identical inputs. |

<a id="branches"></a>

At review time, `integrate/storage-r2` ([72e0ade8](#integration-notes "Local integration revision and evidence")) was 77 commits ahead of `main` and included six of the ten original tasks. The remaining four are listed below. Changes to the same files alone do not establish a merge conflict.

| Outstanding branch | What to cross-check |
| --- | --- |
| `lane/source-io-merge` | Check that file splitting, interface handling and incremental saves in `source_v4` reconstruct the same source as Git merges. |
| `lane/cache-fromtext` | Review cache rebuilding, interrupted save recovery and external source changes together in `document_io/session.rs` and `window_session.rs`. |
| `lane/edit-inputs` | Check that document commands, CLI and MCP share validation and that ordinary write inputs cannot invoke operations reserved for external changes. |
| `lane/final-values` | Check that `scene/document.rs`, queries and exports agree on binding and override results, diagnostics for unsupported features and layout inputs. |

<a id="stage-2"></a>

### 2. Make designs readable and editable outside the app

| Task | Prerequisites | Acceptance criteria |
| --- | --- | --- |
| <a id="task-2a"></a>[2A. Flow sources and compatibility](#gap-source "Save and reopen Flows and references before screens exist") | [1A Design rules](#task-1a "Define Flows, calls and outcomes"), [1B Branch review](#task-1b "Compare changes across the four outstanding branches"), [1C Compatibility](#task-1c "Compare component reads across tools") | Save and reopen a provisional or established Flow without screens. Preserve [Actions and Contracts](../roadmap/engine.md#unit-2a-4 "Inputs, direct and propagated Outcomes, and successors") and the original expectations through extraction, moves and renames. Keep open choices distinct from broken references. Open older projects without requiring a Flow. Specify supported reads, writes and migrations. Protect unknown required data from overwrite. |
| <a id="task-2b"></a>[2B. Resolve and edit paths](flow.md#one-design-three-editing-modes "Identify a visit and edit only its branch") | [2A Flow sources](#task-2a "Save and reopen Flows and references before screens exist") | Follow selected paths across Invocations and Handoffs. Preserve repeated visits and the source of hidden steps. Edit the second visit without changing other visits. If ownership is ambiguous, ask the designer to choose the shared definition or branch. Compare after undo, redo and reopening. |
| <a id="task-2c"></a>[2C. Make screen results consistent](#gap-results "Compare layout, rendering and query results") | [1B Branch review](#task-1b "Compare changes across the four outstanding branches"), [1C Compatibility](#task-1c "Compare component reads across tools"), [1D Measurement baseline](#task-1d "Define comparable performance measurements") | Resolve final values and their origins across properties, tokens, bindings, Variants, slots and nested instances. Layout, rendering, hit testing, preview and supported exports agree on text, size, spacing, visibility and child order. Report unsupported items with their locations. |
| <a id="task-2d"></a>[2D. Navigation and machine-readable handoff](flow.md#design-detail-and-collaboration "Find uses and share evidence with other tools") | Start after [1C Compatibility](#task-1c "Compare component reads across tools") and compare with [2A Flow sources](#task-2a "Save and reopen Flows and references before screens exist"), [2B Path editing](#task-2b "Identify a visit and edit only its branch"), [2C Screen results](#task-2c "Compare layout, rendering and query results") | Edit one property in the mixed component and reopen it. Compare IDs and values across all three readers and check that unrelated files are unchanged. Look up definitions, uses and diagnostics by ID. From the source or derived JSON or YAML, identify original expectations, the current path, the first difference and its cause, open decisions and referenced versions. |
| <a id="task-2e"></a>[2E. Define the smallest unit of change and recovery](#gap-recovery "Recover a single edit spanning multiple files") | Start with [2A Flow sources](#task-2a "Save and reopen Flows and references before screens exist") and cross-check against [2B Path editing](#task-2b "Identify a visit and edit only its branch") | Recover a Flow and its screen together. Apply the same rule when extracting a shared Flow and changing both callers. After interruption, disk failure or cache deletion, files from different revisions never mix. Users can tell whether unsaved work can be recovered. |

The **first engine review** can take place when the examples from [Stage 2 · Shared engine](#stage-2 "Make designs readable and editable outside the app") can be opened with an empty cache, edited and checked again in another tool. Editing in the app still requires a separate review.

<a id="stage-3"></a>

### 3. Let a designer complete a task in the editor

On macOS, treat each Feature as a page for its related Flows. Let designers focus on a screen from within a Flow, then return to the same call and visit. The exact layout and tools remain open.

| Task | Prerequisites | Acceptance criteria |
| --- | --- | --- |
| <a id="task-3a"></a>[3A. Basic editing](flow.md#screens-and-ui-elements "Open a project and edit screens and elements") | [2C Screen results](#task-2c "Compare layout, rendering and query results"), [2E Save and recovery](#task-2e "Recover a single edit spanning multiple files") and screen design | Create and open a real Git project, then place screens, components and elements. Select, move and resize items, edit text, styles, layout and instances, then undo, save and reopen. Every exposed control works, including Korean text composition and keyboard navigation. |
| <a id="task-3b"></a>[3B. Design across three modes](flow.md#one-design-three-editing-modes "Edit one design across three modes") | [2B Path editing](#task-2b "Identify a visit and edit only its branch"), [2D Navigation and handoff](#task-2d "Find uses and share evidence with other tools"), [3A Basic editing](#task-3a "Open a project and edit screens and elements") | Start in Scenario, User Flow or Flow. Combine paths within one task, extract a shared Flow and connect screens. Locate and edit the same call and visit in all three modes. Switching modes alone leaves the Git diff unchanged. Definitions, uses, renames and diagnostics point to the same object. |
| <a id="task-3c"></a>[3C. Review the experience](#acceptance "Compare the experience after success, cancellation and expiry") | [3B Editing across modes](#task-3b "Edit one design across three modes") | Compare visible steps, choices and retained input against the original Scenarios before and after extraction. Show the first difference with its evidence. Once screens exist, check messages, focus and accessibility too. Preview and comparison leave the source unchanged. Check variations by screen size and platform. |
| <a id="task-3d"></a>[3D. Continue after an external edit](flow.md#live-updates-from-saved-project-files "Review the Git diff and resume after an external edit") | [3B Editing across modes](#task-3b "Edit one design across three modes") and basic file watching | Change just the cancellation message in the app and inspect the Git diff. Save a further edit to that message with an outside tool, see the location of the change and continue editing at the same visit. |

For the [first hands-on review](../roadmap/acceptance.md#first-use "Design, change and recover an experience in an empty Git project"), complete [Stage 3 · Editor review](#stage-3 "Create and review the sign-up and recovery paths in the app") without a finished example or terminal. Start with the four PASS paths, extract verification, edit only the sign-up cancellation branch and recover after an interrupted save. Demonstrate that the comparison detects a lost entry before correcting it.

<a id="stage-4"></a>

### 4. Bring reuse and collaboration into everyday editing

Engine work on the tasks below can proceed alongside [Stage 3 · Editor review](#stage-3 "Let a designer complete a task in the editor") as soon as the relevant specifications in [Stage 2 · Shared engine](#stage-2 "Make designs readable and editable outside the app") are settled. Final acceptance takes place in the editor.

| Task | Prerequisites | Acceptance criteria |
| --- | --- | --- |
| <a id="task-4a"></a>[4A. Values, assets, tokens and media](flow.md#values-assets-and-tokens "Review values, assets, tokens and media replacement") | [2C Screen results](#task-2c "Compare layout, rendering and query results") and asset reference rules | Values edited together remain independent afterward. Imported assets can be referenced immediately, moved between folders and reused. They survive removal of the last placement and reopening. Register inline vectors explicitly. Designers choose their own token hierarchy. Replacing an SVG with a PNG preserves placement and reveals any lost interactions within the image. Distinguish audio without a visual element from video playback and controls. |
| <a id="task-4b"></a>[4B. Project packages](flow.md#reusing-designs-across-projects "Inspect public resources and version changes") | [2A Flow sources](#task-2a "Save and reopen Flows and references before screens exist"), [2B Path editing](#task-2b "Identify a visit and edit only its branch"), [2C Screen results](#task-2c "Compare layout, rendering and query results"), [2D Navigation and handoff](#task-2d "Find uses and share evidence with other tools") and asset publication rules | Reference verification Flows, screens, components, tokens and assets published by other projects at locked versions. Sources remain read-only when following internal references. Before changing versions, review impacts and items needing replacement. Returning to the previous version remains possible. |
| <a id="task-4c"></a>[4C. Git and external editing](#gap-recovery "Merge independent changes and reload external edits") | [2D Navigation and handoff](#task-2d "Find uses and share evidence with other tools"), [2E Save and recovery](#task-2e "Recover a single edit spanning multiple files") | Stage edits to independent branches of a Flow separately in a real repository and merge them. Explain required companion changes and locate conflicts. Apply the [live update criteria](flow.md#live-updates-from-saved-project-files "Open live update criteria") to check the last change, recovery from incomplete saves, protection of unsaved edits and indicators for offscreen uses. |
| <a id="task-4d"></a>[4D. Work with an agent](#gap-agents "Review queries, proposals, approvals and undo") | [2D Navigation and handoff](#task-2d "Find uses and share evidence with other tools"), [2E Save and recovery](#task-2e "Recover a single edit spanning multiple files") and a decision on session permissions | Starting from the selected visit, query the design, present evidence, propose an edit, approve or reject it, then review and undo applied changes. Cancelling a request withdraws its pending approval. Ending the session clears outstanding approvals and releases locks. Applied changes remain traceable. Enforce read and write permissions separately and block operations outside the approved scope. Check the [same task in both routes](../roadmap/editor.md#task-4d "Compare skills, tools and permissions in the app and over external MCP"). |

[Agent collaboration at launch](../roadmap/acceptance.md#policy "In-app agent, external MCP and task skills") requires installed CLI sessions and external MCP clients to share operation definitions and task guidance with separate permissions. Update coverage and skills [in the feature PR](../roadmap/acceptance.md#feature-updates "Update tools, resources, guidance and skills together"). Direct API key connections require separate policy review.

<a id="stage-5"></a>

### 5. Performance and final acceptance

The following figures come from earlier runs on a development machine (M3 Max). The two builds used different replay methods and conditions. These records establish neither current `main` performance nor a passing result on reference hardware.

| Evidence | Observations | Costs to isolate when measuring again |
| --- | --- | --- |
| [Storage and editing measurements (ADR-0158)](../adr/ADR-0158-measurement-scope-and-open-save-budgets.md "Open Storage and editing measurements (ADR-0158)"), [374059e2](https://github.com/taeyoon0137/project-stellar/commit/374059e2076d6a484802e09ab3bd70c1d094f850 "Build used for large document measurements") | With 200,000 active nodes, property edit p99 was 152.3–155.7 ms and the first save took 5.844–6.175 seconds | Scene reconstruction for large containers, initial full encoding, repeated saves and stalls during editing |
| [Variant switching (ADR-0168)](#variant-evidence "Inspect the Variant switching measurement") | With 20,000 visible nodes, warm Variant switching p99 was 11.83–12.95 ms | Reevaluating changed definitions and instances, layout and rendering |
| [Pan render graph (ADR-0169)](#pan-evidence "Inspect the Pan measurement") | Pan render graph p99 was 0.81, 1.30 and 1.32 ms. Two of three runs exceeded the 1.25 ms stage budget | Finding visible items, graph reuse, command encoding and total Pan time |

1. From [1D Measurement baseline](#task-1d "Define comparable performance measurements") onward, record source opening, first save, repeated saves, Git merges and time from external save to visible update separately. Distinguish these from input response time and count missed and duplicate updates.
2. From [Stage 2 · Shared engine](#stage-2 "Make designs readable and editable outside the app") onward, compare incremental and full evaluation of the same design. Avoid expanding all paths in advance, even with frequent repeated calls and branching. Once results agree, prioritize improving edits to large containers, Variant switching and Pan.
3. From [Stage 3 · Editor review](#stage-3 "Let a designer complete a task in the editor") onward, measure from actual app input receipt through GPU submission and presentation scheduling. Include text, token and component edits, mode switches, overlaying selected Scenarios, comparing paths and interactions during package updates and external edits. Follow the [reference hardware and document requirements](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#52-reference-hardware-for-performance "Open reference hardware and document requirements") and [performance contract](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#6-interaction-performance-contract "Open performance contract"). On an M1 with 16 GB, p50, p95 and p99 must stay at or below 5, 7 and 9 ms respectively, with a controllable upper bound of 10 ms. Selection and hover must take at most 8 ms, GPU p99 at most 4 ms and each uninterrupted period on the UI or document thread at most 2 ms. The presentation queue must stay within one frame.
4. For final review, open a project with two linked packages in a fresh working tree and repeat [the design tasks](#acceptance "See the sign-up and account recovery criteria"). Record user paths, actual screens, Git changes, queries from other tools, reopening and recovery results, and performance measurements together. Leave any unchecked item marked as unverified.

<a id="integration-notes"></a>

#### Local integration measurements

The integration branch holds the reports for build `3d34ddd2`. With the local Git history available, use these read-only commands to see the measurements at revision `72e0ade8`.

<a id="variant-evidence"></a>

**Variant switching** · Compare the time spent in layout and rendering.

```sh
git show 72e0ade8:docs/adr/ADR-0168-layout-incremental-correctness-and-interaction-latency.md | sed -n '250,284p'
```

<a id="pan-evidence"></a>

**Pan** · Compare the render graph cost with the overall time spent panning.

```sh
git show 72e0ade8:docs/adr/ADR-0169-render-pan-frame-cost-and-visible-candidates.md | sed -n '244,274p'
```

## Relationship to the existing plan

Reuse the following work. The specification, editing across all three modes and call-level verification require additional work.

| Area | Existing work |
| --- | --- |
| Storage and recovery | [Storage and migration (V)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-v-결정론적-청크-저장-세대-전환과-스키마-마이그레이션 "Implementation plan for storage and migration") · [Autosave, assets and recovery (XIII)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xiii-자동-저장-외부-파일-에셋폰트와-복구 "Implementation plan for autosave, assets and recovery") |
| Editing | [Document model (VI)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-vi-문서-도메인-모델과-그래픽-노드 "Implementation plan for document model") · [Commands and undo (VII)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-vii-command-트랜잭션과-창별-undoredo "Implementation plan for commands and undo") · [Tokens and bindings (VIII)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-viii-토큰-표현식과-통합-binding-graph "Implementation plan for tokens and bindings") · [Components and accessibility (IX)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-ix-component-property-drilling-상태-머신-view-variant와-접근성 "Implementation plan for components and accessibility") |
| Rendering and preview | [Layout and text (X)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-x-결정론적-레이아웃과-텍스트-엔진 "Implementation plan for layout and text") · [Rendering and hit testing (XI)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xi-scene-snapshot-hit-test와-metaldirect3d-12-렌더러 "Implementation plan for rendering and hit testing") · [Prototyping and context (XXX)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxx-로드맵--노드-기반-프로토타이핑과-component-context "Implementation plan for prototyping and context") |
| Editor | [Native shell (XII)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xii-앱-프로세스-스레드-모델과-네이티브-셸-통합 "Implementation plan for native shell") |
| Git and packages | [Git changes (XIV)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xiv-시스템-git-semantic-diffstagingconflict "Implementation plan for git changes") · [Shared libraries (XV)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xv-git-기반-외부-componenttoken-library "Implementation plan for shared libraries") |
| Agents | [MCP and agents (XIX)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xix-로드맵--mcp-서버와-외부-에이전트-편집 "Implementation plan for mcp and agents") · [CLI and Git drivers (XXIV)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "Implementation plan for cli and git drivers") · [Agent tools and panel (XXIX)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxix-로드맵--3계층-에이전트-도구와-내장-에이전트-패널 "Implementation plan for agent tools and panel") |
| Verification | [Performance and release (XVI)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xvi-성능-게이트-보안-진단-패키징과-초기-릴리스 "Implementation plan for performance and release") · [File specification (XXVIII)](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxviii-로드맵--파일-포맷-공개-명세 "Implementation plan for file specification") |

- **Initial release** — The [previous exclusion check](../task-reports/XVI.11.8.md "Features withheld from earlier builds") documents earlier behavior. Complete the [build transition](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#agent-release "Update checks, bundling, skills and evidence") and [agent acceptance checks](../roadmap/acceptance.md#policy "In-app and external use at launch") before assessing the initial release.
- **Separate scope** — The Windows editor remains [deferred](../adr/ADR-0006-windows-support-deferred.md "Open deferred"). The first design task can proceed independently of the terminal, plugins and full application code generation. This plan grants no approval for a UI layout, final storage syntax, merging existing changes or deployment.
