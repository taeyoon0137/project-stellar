# Designing product experiences in Stellar

**English** · [한국어](flow.ko.md "Korean edition of the Stellar design principles")

Stellar helps teams **design the experience of using a product**. Start with what someone wants to accomplish. What do they see and choose? How does the product respond? For example, if someone cancels identity verification, specify where they return, which fields retain their values and what they can try next.

Stellar is an editor for designing product experiences in a project folder. The **product design specification** defines how to express user paths, screens, states and calls consistently. Designers follow these relationships in the editor to find definitions and uses and see how a change affects other experiences. A saved design must carry the same meaning outside the editor.

Visual quality and feasibility help a team assess the experience. Git and agents support collaboration. Responsive editing lets designers compare alternatives quickly. The [product acceptance criteria and work plan](product-plan.md "Design tasks and acceptance criteria for each stage") connect each goal to tasks people can perform.

This document expands on [Architecture §2, Product definition](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#2-product-definition "Stellar’s purpose and design scope"). The examples and review criteria describe product requirements. The [final section](#existing-foundations-and-review-order "Current support and the order of the next design reviews") distinguishes them from the foundations already in the repository.

## Definitions from Flow

The terms below follow [taeyoon0137/flow](https://github.com/taeyoon0137/flow/tree/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en "Original Flow definitions and examples in English") at [commit `1f990aed`](https://github.com/taeyoon0137/flow/commit/1f990aedf9821aadb92403b947be8a5f987d7f7e "Revision used for the design process and examples"). This section summarizes the source. The remaining sections describe how Stellar should use it.

| Term | Meaning |
| --- | --- |
| Scenario | One sequence of Actions a person experiences in a particular case. It can cross Flow boundaries. It contains no branches or hidden operations. |
| User Flow | The visible paths of Scenarios for one task, overlaid to show shared steps and branches. Neither a Scenario nor a User Flow can run or be invoked. |
| Flow | The smallest unit of functionality that serves one purpose. A Flow has one entry point. Other Flows can invoke it. It can work without displaying a screen. |
| Action | One operation in a particular Flow Execution. A View Action interacts with the user, a System Action interacts with an outside system and a Flow Invocation calls another Flow. |
| Feature | A group of related Flows. Each Flow belongs to one Feature. Features cannot be nested or invoked. Membership does not determine which Flows call one another. |

- [Contracts and Features](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/02-flow.md#22-contract "Inputs, direct Outcomes, shared Failure codes and Feature membership"). A Contract identifies the input, direct Completions and Failures, their value formats and any Successor Flow. Failure codes share a meaning and format throughout the application. Cancellation and Crash are predefined. The direct Failure list omits both, along with Failures that bubble up.
- [Actions](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/03-action.md#32-classes-of-action "Screen, Sheet, Dialog, Networking, Local, External and Flow Invocation"). A View Action presents a Screen, Sheet or Dialog. A System Action interacts with a server (Networking), device (Local) or another application or page (External). A Flow Invocation starts a child execution. Each call creates a distinct execution.
- [Execution lifetime](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/04-execution.md "Live Actions, Completion, release and Termination"). **Completion and Termination are separate.** A person can submit an address, return to a Live screen and correct it, producing another Completion in the same execution. A Failure releases all its Actions. Ending without any Outcome counts as Cancellation.
- [Invocation and Handoff](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/05-composition.md#51-invocation-and-handoff "Who receives a Completion and where the next execution starts"). An **Invocation** delivers Outcomes to the caller. A **Handoff** accompanies a Completion and starts a successor under the same parent. It adds no Action. The original Completion keeps its recipient. Only a Handler passed on to the successor can receive the successor’s Completion. The predecessor receives none of its successor’s Outcomes.
- [Handling Failures](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/05-composition.md#55-handling-failures-and-bubbling "Failure handling at a call, after a Handoff and at the application root"). The first matching Handler at the call site handles the Failure. Without a match, an invoked Flow’s Failure bubbles up with the same code and value. For a successor, the parent checks only the original call’s Handlers. An unmatched Failure stops there. The ApplicationFlow cannot hand off. Any Failure it receives and leaves unhandled ends the application.

<a id="design-process"></a>

## From Flow to screens

**A Flow describes a user experience around one purpose.** Start with what the person needs to do, then design the necessary screens. If the purpose is clear, define a Flow directly. If the branches are clear, start in User Flow. If all you know is what happens to one person, start in Scenario. The [design process in Flow](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/05-composition.md#L153-L181 "How to find reusable Flows and compare the result with the original Scenarios") suggests this last route for new and existing products. Stellar adds screen editing within the Flow. Designers can switch modes at any time.

1. **[Record concrete cases.](product-plan.md#task-3b "Write a Scenario before deciding what to reuse")** For sign-up with PASS, a Korean mobile identity verification service, follow a new user through success. Add separate cases for expiry, cancellation and leaving partway through. Record what the person does, sees and expects next. For an existing product, start with observations.
2. **[Overlay one task’s Scenarios.](product-plan.md#task-3b "Find shared steps and branches in User Flow")** Identify the steps shared up to the start of verification. Show the different returns as branches. Account recovery has its own User Flow even though it also uses PASS.
3. **[Extract an independent purpose.](product-plan.md#task-2a "Preserve references as a sequence becomes a reusable Flow")** During or after the overlay, separate identity verification into a Flow. Sign-up and account recovery each call it. Keep the return destination and retained entries with each caller.
4. **[Describe how the Flows connect.](product-plan.md#task-1a "Define the Contract and include steps that do not require a screen")** Specify why verification starts, what counts as success or expiry and how each caller handles cancellation. Add hidden Actions such as checking availability where they affect the choices offered.
5. **[Design one screen at a time.](product-plan.md#task-3a "Edit a screen in the context of its Flow")** Treat each Feature as a page for its related Flows. Focus on the screen for a selected step, then return to the same visit. Reuse a screen in different states. Leave steps that need no screen as they are.
6. **[Compare with the original Scenarios.](product-plan.md#task-3c "Locate the first difference between expected and current experiences")** Trace the combined Flows. If cancelling now clears the form, point to the first difference and its source. Correct the design or explicitly revise the expectation.

```mermaid
flowchart LR
    accTitle: PASS identity verification during sign-up
    accDescr: Verification advances sign-up on success. Cancellation returns to the form with entries preserved. Expiry returns to the form with a retry prompt. Both return paths allow another attempt.
    A["Enter sign-up details"] --> B["Verify identity with PASS"]
    B -->|Completed| C["Next sign-up step"]
    B -->|Cancelled| D["Sign-up form · entries retained"]
    B -->|Expired| E["Sign-up form · offer a retry"]
    D -->|Try again| B
    E -->|Try again| B
```

The initial form, the return after cancellation and the retry prompt can all use the same sign-up screen. In this example, the PASS Flow takes a reason for verification, completes when identity is confirmed and reports expiry as a direct Failure. Cancellation is already common to all Flows. The caller decides what the person sees while waiting and where they return.

## One design, three editing modes

**Flows are the source of the design.** Scenario and User Flow are editable views of the same work. When designers start with a path, record the steps in a provisional Flow without asking them to settle reuse or draw screens. Keep the links to each step as it moves to its final Flow. Each Flow still belongs to one Feature. Moving it to another Feature changes its grouping alone.

Keep **the original expectation** distinct from **the path the current Flows produce**. For example, save who is signing up, where they start, the choices and visible steps in order, and the expectation that their entries survive cancellation. Link the steps to the design without copying screens, conditions or calls. Edits, extraction and external saves must preserve that expectation until the designer changes it explicitly. Flag any lost or ambiguous links for review. If a designer starts with a Flow and has recorded no expectations, leave the comparison open. Switching modes, selecting a visit or running a comparison leaves Git unchanged.

| Mode | Designing sign-up with PASS, a Korean identity verification service |
| --- | --- |
| Scenario | Enter sign-up details → start verification → cancel → return to the sign-up screen with the fields still filled in. Edit the message shown on return. |
| User Flow | Edit the paths together. Verification advances the user to the next step, cancellation returns them to the form and expiration offers a retry. |
| Flow | Decide where sign-up needs the identity verification Flow and how the experience continues after completion, cancellation or expiration. |

The editor should preserve four things as designers move between modes.

1. **[Keep the selection.](product-plan.md#task-3b "Finding the same visit and call in all three modes")** From one moment in a Scenario, find its branch in User Flow and its call site and Action in Flow. Preserve the selected visit even when the same screen appears twice.
2. **[Make the scope of each change clear.](product-plan.md#task-2b "Choosing whether to edit a shared definition or one branch")** Editing shared copy affects every path that uses it. A message specific to cancellation belongs to the condition and state on that branch. Show which other paths a shared change affects.
3. **[Preserve context.](product-plan.md#task-2b "Distinguishing repeated visits and ambiguous edits")** Cancellation and expiration can lead back to the same screen. If the intended edit is ambiguous, show how the two paths differ and let the designer choose.
4. **[Show open decisions.](product-plan.md#task-1a "Distinguishing valid designs, open decisions and reference errors")** If the options after expiration are undecided, leave them open and continue designing the other screens.

For example, add a message in Scenario only for the return to sign-up after cancellation. User Flow should show it only on that branch. Flow should select the sign-up cancellation handler and screen state. The shared verification Flow and account recovery path stay unchanged. Undo in any mode should remove the change from all three.

<a id="examples"></a>

### Cases that look alike on screen

- In the [biometric payment example](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/06-example.md#L27-L104 "Follow a fingerprint prompt through a screenless biometric Flow"), the person sees payment confirmation and the fingerprint prompt. The invisible choice of authentication method stays in Flow. The payment Flow can receive `LockedOut` from fingerprint authentication and offer a password, even though the intermediate Flow does not declare this Failure.
- In [the Journal example](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/examples/journal/README.en.md#L5-L11 "Compare the destinations after creating and editing an entry"), both saves show the entry. Saving a new entry [closes composition and hands off to the reader](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/examples/journal/src/features/JournalFeature/flows/ComposeFlow/ComposeFlow.ts#L79-L89 "Completion with explicit release and Handoff to ReadFlow"). Back returns to the library. For an existing entry, [the reader invokes editing](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/examples/journal/src/features/JournalFeature/flows/ReadFlow/ReadFlow.ts#L52-L61 "ReadFlow invokes EditFlow and remains available"). Saving updates that same reader. Matching screens alone cannot identify shared steps or decide who receives a result.

## Screens and UI elements

| Role | Design decisions | Example |
| --- | --- | --- |
| Screen | What the person sees and can choose on arrival or return | Sign-up form |
| Component | Reusable structure and behavior, including public properties, events and slots | Phone number field with validation feedback |
| Element | What an individual item communicates or accepts and how it responds | Input field, error text or verification button |
| Frame | Visual arrangement, including position, size, spacing and alignment | A row containing the field and button |

A View Action determines when to display a screen and which input to accept. Several Flows can use the same screen. For a button, the Element describes what an activation means. A Component defines the rules shared by instances of that button. These design roles leave the choice of storage node types open.

### Values, assets and tokens

| Role | Creation and reuse |
| --- | --- |
| Value | Write a literal such as `#FFFFFF` directly on a property. Editing matching values together leaves each occurrence independent afterward. No registration is required. |
| Asset | Imported images (including SVG), audio and video are immediately referenceable. Organize them in project folders and reuse them across the design. Removing the last use leaves the asset available. |
| Token | Give a value, asset or another token a name for reuse. Both `white` and `background.common` are valid. Designers choose any grouping or hierarchy. Importing an asset requires no token. |

Edit a vector drawn directly on a screen in place. Register it as an asset to manage and share it independently. The same rule applies to logos.

### Media presentation and behavior

For media on a screen, separate **the source, its presentation and what people can do with it**. Replacing an SVG with a PNG should preserve the Element, its placement, its size and any action on the entire image. If individual SVG regions had distinct actions, identify any interactions that the replacement cannot preserve. Evaluate the same user experience on the web, iOS and Android while leaving rendering choices to each platform.

For audio playback alone, attach the action to the Flow without creating an empty visual element. Design a play button or progress indicator only when needed. These distinctions leave storage types and platform widgets open.

## Reusing designs across projects

Every project should be usable as a **design package**. Its authors decide what to expose. Other projects use the public contracts to design their own experiences. Following a path into a dependency should leave its source read-only in the consuming project.

- **PASS identity verification.** A project exposes a verification Flow. Sign-up and account recovery each invoke it. On cancellation, one returns to the sign-up form and the other to the account lookup screen. Neither caller needs to know the sequence of verification screens.
- **Design systems.** A project exposes components, tokens and assets. A consuming screen connects a field's public properties and events to its own state and behavior. A Flow that uses a shared screen determines when to present it.

The messages and branches illustrate design choices. They make no claims about the actual service's API or policies.

## Design detail and collaboration

**The boundary is the difference people experience.** Defining and maintaining the product's API specifications, data models and business rules is outside Stellar's scope. A technical change that leaves the user's choices and outcomes intact should leave the Flow intact too.

| Situation | Experience to design in Stellar | Implementation or policy decisions |
| --- | --- | --- |
| Verification takes time | Waiting feedback, whether the person can cancel and where they return | API request and response formats, network retries |
| A person leaves a form | Which fields they must fill in again on return | Data schema and storage location |
| A verification method is unavailable | How to explain the restriction and offer alternatives | How to evaluate and enforce the restriction |

Reflect existing policies when they change the available choices. For example, design how to show the time left before another attempt, leaving the duration open if it has yet to be set.

A Git review should reveal which paths through a task changed. An agent should be able to read the same design, trace the user's path through connected Flows, screens and states, identify package versions and open decisions, and propose edits. Preserve those relationships in a JSON or YAML handoff. Distinguish the designer’s expectation from what the saved Flows currently produce, and point to the first difference.

Start an agent task from the designer's selection. For instance, “Do people keep their entries when they cancel verification during sign-up?” The agent should point to the call site and the state on return, or flag an open decision if the design leaves it unspecified. A proposed change should identify affected paths and shared definitions. Designers must be able to review and undo applied changes.

The goal is an in-app panel where people can work with a CLI they install and sign in to, or a model they connect with their own API key. Outside tools use the CLI and MCP to work with the same design. Keep in-app session permissions distinct from grants to outside tools. [Architecture §31, MCP and external agents](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#31-mcp-and-external-agent-roadmap "Agent connections and session permissions") currently limits in-app connections to a user-installed CLI. The technical design for API key connections remains open.

At launch, [the in-app agent and external MCP clients](../roadmap/acceptance.md#policy "Two routes to the same design operation") use shared task skills. For example, before changing a cancellation message, locate the branch and uses of the shared definition. [Update tools and skills together](../roadmap/acceptance.md#feature-updates "Keep feature support and verification in sync") as design features evolve.

## Live updates from saved project files

**People should see the latest saved design and where it changed while the project stays open.** For example, a designer is looking at the return from cancelled verification during sign-up. An external agent edits the cancellation message and saves it. The new text appears in place with a brief indication of what changed, without refreshing, switching windows, committing to Git or connecting an agent session.

The latest valid save in the open working tree determines the result. Coordination between external writers, keystrokes and task progress are outside scope. [Architecture §22.5, External file changes](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#225-external-file-changes "How Stellar reloads saved files and protects unsaved edits") defines how to reload the source and protect edits.

| Situation | Observable acceptance criteria |
| --- | --- |
| Edit a message on one path | Preserve the visit, selected element and zoom in Scenario. Only the corresponding cancellation branch changes in User Flow and Flow. Expiry and account recovery stay intact. |
| Edit a property tied to implementation | After an external edit to a component's solid background alone, Git shows the [`background-color`](property_model.md "How design properties map to CSS, including background color") change in that definition file. Instances without an override display the color corresponding to the CSS value. |
| Edit a shared definition | Changes to token values or asset references reach the affected uses. People can locate offscreen changes without the editor moving their viewport on its own. |
| Review the same source with an agent | Reopening the source and reading it through the app, CLI and MCP yield consistent results. A JSON or YAML handoff preserves the changed paths and references. Label unidentified writes as external changes. Indicators leave no Git diff. |
| Save multiple files or switch branches | Keep the last valid view and locate invalid references or parse errors. Recover automatically after correction and display the last valid save without requiring further input. |
| Change the same property during an edit | Wait for the gesture to finish. Preserve independent edits. When changes conflict, autosave must never silently overwrite either side. |
| Save repeatedly in a large project | Record time to the visible result and any missed updates. Panning, zooming and editing must still meet the existing input response requirements. |

Check the actual screen and change indication against the source diff and the reopened design. File watcher events alone cannot demonstrate a visible update.

## Existing foundations and review order

The table describes the [reviewed baseline](../roadmap/README.md#baseline "Versions of the app and engine used for review"). The [review of unmerged drafts](../roadmap/draft-review.md#summary "What to retain and what to revisit in each draft") records reusable work and gaps separately.

| Order | Evidence in the repository | What to establish next |
| --- | --- | --- |
| [1. Storage](product-plan.md#task-2a "Saving and reopening Flow sources across versions") | [View definitions](../../crates/document/src/definitions.rs "Identifiers and ownership of documents, pages and Views") and [component definitions](../../crates/document/src/component/definition.rs "Component definition trees, public properties and slots") each have an ID and a root Frame. [Text sources](../spec/text-source-v4.md "Source file layout and rules for references by ID") use IDs for references. | Identify Flows, Actions, call sites and screens across renames and layout changes. Switching modes alone must leave the Git diff unchanged. Reopening a saved design must restore the branches and open decisions. |
| [2. Engine](product-plan.md#task-2b "How to resolve paths and apply edits to the source") | The [prototype graph](../../crates/prototype/src/lib.rs "Building the graph from bindings and state machines") derives from existing bindings, expressions and state machines. | Derive visible paths from Flows and map edits back to the owning definitions. Compare cancellation, repeated visits and distinct internal paths between the same screens. |
| [3. Packages and collaboration](product-plan.md#stage-4 "Acceptance criteria for packages, Git and agent collaboration") | [External resources](../../crates/dependencies/src/library_snapshot.rs "Read-only library resources by version") distinguish components, token sets and tokens. A lockfile pins versions for [external references](../../crates/dependencies/src/external_ref.rs "Package references by dependency name and resource ID"). | Define how to reference public Flows, screens and assets. People and agents should be able to trace which calls and paths a version change affects using the same evidence. |
| [4. Performance](product-plan.md#stage-5 "Performance measurements and final product acceptance") | The [interaction performance contract in Architecture §6](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#6-interaction-performance-contract "Timing budgets from input receipt through presentation scheduling") measures from input receipt to GPU submission and presentation scheduling. | Measure mode switching, single-branch edits and shared package updates separately. Check whether the editor can recompute the selected path and affected parts without expanding every possible route through branches and loops. |

[File watching](../../crates/runtime/src/app/autosave/external.rs "Source change detection in the project watcher") and [per-window reconciliation](../../crates/runtime/src/window_session.rs "How each window compares disk changes with local edits") exist. Two cases still need verification. The last change must reach the view after a full queue with no further save, and a change confined to a shared definition must identify its affected uses. The [macOS shell](../../apps/macos/Stellar/AppDelegate.swift "The current macOS app window") opens an empty window under [ADR-0098 on the macOS shell reset](../adr/ADR-0098-shell-ui-reset.md "Decision to clear the macOS editor UI ahead of its redesign"). The canvas behavior above remains unimplemented.
