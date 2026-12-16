# Stellar product roadmap

**English** · [한국어](README.ko.md "Stellar 제품 로드맵 한국어판")

[Implementation units and weights](weights.md "Choose an outcome to review in one pull request") · [PR evidence](coverage.md "Check what counted and what remains open") · [Review and approval](#review "What the owner reviews before publication")

**The goal for the first hands-on review is to start with an empty project, design a sign-up Flow, edit only the return from cancelled identity verification and reopen it.** Account recovery uses the same verification Flow and must remain unchanged. Compare the design specification, what the editor shows and what Git records for this one task.

[Where to start](#first "Four investigations that can run in parallel") · [Dependencies and progress](#dependencies "Find the next work and its prerequisites") · [Evidence by revision](#baseline "Separate shared and local work") · [Earlier work](implementation.md#coverage "Review the full engineering plan") · [Review and release criteria](acceptance.md "Compare engine review, first use, launch and product acceptance") · [Handoff](#resume "Record findings and the next action")

<a id="scope"></a>

## What people need to accomplish

The [design model](../design/flow.md "Design screens from Flows") defines what people design. The [product plan](../design/product-plan.md#acceptance "Review the intended user journeys") describes the experience when it works. Use this roadmap to find outstanding work and the evidence needed for each capability.

| Required experience | Work to review | When to assess it |
| --- | --- | --- |
| Record user choices and outcomes before drawing screens. | [1A · Flow semantics](engine.md#task-1a "Trace two calls to a shared verification Flow and show where each returns.") · [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") · [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") | [Engine review](acceptance.md#engine "Save, edit and reopen outside the app") |
| Find definitions, uses and open questions in a saved design and hand it to another tool. | [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types.") · [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") · [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.") | [Engine review](acceptance.md#engine "Independently reach the same answer and check recovery") |
| Design screens one at a time and edit the same visit across three modes. | [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") · [3A · Basic editing](editor.md#task-3a "Create a Git project and edit a screen, component and element.") · [3B · Three editing modes](editor.md#task-3b "Keep the same visit selected across Scenario, User Flow and Flow.") | [First hands-on review](acceptance.md#first-use "Create a sign-up experience from an empty project") |
| Review success, cancellation and expiry. Continue editing after an external save. | [3C · Experience review](editor.md#task-3c "Compare what people can do after success, cancellation and expiry.") · [3D · Live file updates](editor.md#task-3d "Show the latest valid saved change at the current visit.") | [First hands-on review](acceptance.md#first-use "Inspect retained input and external changes") |
| Review independent changes in Git and use shared components, tokens and assets. | [4C · Git collaboration](editor.md#task-4c "Review and merge independent edits by user path.") · [4A · Assets and media](editor.md#task-4a "Reuse imported assets and replace a source without replacing the element.") · [4B · Design packages](editor.md#task-4b "Reuse a verification Flow and a design system across projects.") | From the [initial release](acceptance.md#release "Scope of reuse and Git collaboration at launch") |
| Use shared task skills to review and apply changes with the in-app agent and external MCP clients. | [4D · Agent collaboration](editor.md#task-4d "Review an edit with evidence and control its approval and undo.") · [Feature updates](acceptance.md#feature-updates "Keep tools and guidance current with every feature") | [Required at launch](acceptance.md#policy "Check in-app and external connections, permissions and skills") |
| Reuse entire projects as design packages and collaborate with both packages connected. | [4A · Assets and media](editor.md#task-4a "Reuse imported assets and replace a source without replacing the element.") · [4B · Design packages](editor.md#task-4b "Reuse a verification Flow and a design system across projects.") | [Product acceptance](acceptance.md#product "Evaluate two packages and agent collaboration in one project") |
| Edit large projects responsively and get the same result on reopening. | [1B · Pending changes](engine.md#task-1b "Compare source, cache, editing and resolved values with the shared baseline.") · [1D · Measurement baseline](engine.md#task-1d "Separate input, storage and external refresh timings.") · [App performance](acceptance.md#performance "Correctness, input latency and measurement conditions") | Measure throughout. Recheck at release and product acceptance. |

<a id="first"></a>

## Where to start

**Use sign-up and account recovery as two callers of the same PASS identity verification Flow.** Start the following [specification and engine investigations](engine.md "Tasks for the shared example and technical review") in parallel. Use fictitious data without contacting a live service.

| Work | Record first | Decision it supports |
| --- | --- | --- |
| [1A · Flow semantics](engine.md#task-1a "Trace two calls to a shared verification Flow and show where each returns.") | Expected success, cancellation, expiry and retry paths for both callers, including screenless steps and open questions | Which relationships to persist and which definition each view edits |
| [1B · Pending changes](engine.md#task-1b "Compare source, cache, editing and resolved values with the shared baseline.") | Behavior, risks and reasons to keep, revise or exclude each [unmerged change](../design/product-plan.md#branches "Compare source I/O, caching, edit inputs and resolved values") | Which changes belong in the baseline and which need more evidence |
| [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types.") | Differences between the reader, CLI and MCP for one mixed component | Which compatibility problems to address before extending the format |
| [1D · Measurement baseline](engine.md#task-1d "Separate input, storage and external refresh timings.") | A comparison with matching revisions, hardware, data, cache conditions and intervals | Which scenarios to repeat and which results to exclude |

Agree on the meaning of the example first. File syntax and a public format version require separate decisions. The code review leaves the decision to merge open.

<a id="dependencies"></a>

## Dependencies and progress

Each task links to its implementation scope and checks. **Start independent work as soon as the necessary inputs exist. Close a task only after comparing all prerequisite results.** The starting points below refer to the [reviewed revision](#baseline "Revision and limits of the evidence"). End-to-end verification remains open for every product task.

| Work | Starting point | Required to close | First action |
| --- | --- | --- | --- |
| [1A · Flow semantics](engine.md#task-1a "Trace two calls to a shared verification Flow and show where each returns.") | Definitions only | — | Write expected paths for sign-up and recovery. |
| [1B · Pending changes](engine.md#task-1b "Compare source, cache, editing and resolved values with the shared baseline.") | Local branches | — | Record what to keep, revise or omit. |
| [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types.") | Known discrepancy | — | Compare the same component by ID in each reader. |
| [1D · Measurement baseline](engine.md#task-1d "Separate input, storage and external refresh timings.") | Historical results | — | Fix the revision, data, cache and measurement interval. |
| [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") | Missing format | [1A · Flow semantics](engine.md#task-1a "Trace two calls to a shared verification Flow and show where each returns.") · [1B · Pending changes](engine.md#task-1b "Compare source, cache, editing and resolved values with the shared baseline.") · [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types.") | Round-trip a screenless Flow and reopen a legacy project. |
| [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") | Missing visit model | [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") | Trace a return to the correct call and undo the edit. |
| [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") | Partial engine | [1B · Pending changes](engine.md#task-1b "Compare source, cache, editing and resolved values with the shared baseline.") · [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types.") · [1D · Measurement baseline](engine.md#task-1d "Separate input, storage and external refresh timings.") | Compare incremental and full results for a Variant change. |
| [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") | Partial readers | [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types.") · [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") · [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") · [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") | Read a mixed component and check the handoff against the source. |
| [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.") | Journal exists | [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") · [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") | Interrupt a save and check both definitions after reopening. |
| [3A · Basic editing](editor.md#task-3a "Create a Git project and edit a screen, component and element.") | UI pending | [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") · [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.") | With the editor design agreed, save and reopen a screen. |
| [3B · Three editing modes](editor.md#task-3b "Keep the same visit selected across Scenario, User Flow and Flow.") | Editor pending | [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") · [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") · [3A · Basic editing](editor.md#task-3a "Create a Git project and edit a screen, component and element.") | Start with the Flow and connect its screens. Switch modes with a clean diff. |
| [3C · Experience review](editor.md#task-3c "Compare what people can do after success, cancellation and expiry.") | Single-view basis | [3B · Three editing modes](editor.md#task-3b "Keep the same visit selected across Scenario, User Flow and Flow.") | Compare retained input, focus and next actions without writing preview state. |
| [3D · Live file updates](editor.md#task-3d "Show the latest valid saved change at the current visit.") | Watcher exists | [3B · Three editing modes](editor.md#task-3b "Keep the same visit selected across Scenario, User Flow and Flow.") | Keep selection and zoom after an external copy edit. |
| [4A · Assets and media](editor.md#task-4a "Reuse imported assets and replace a source without replacing the element.") | Partial catalog | [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") | Check references, asset retention and loss of interactions on replacement. |
| [4B · Design packages](editor.md#task-4b "Reuse a verification Flow and a design system across projects.") | Limited exports | [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") · [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") · [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") · [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") | Follow references and preview the effect of changing a pinned version. |
| [4C · Git collaboration](editor.md#task-4c "Review and merge independent edits by user path.") | Git primitives | [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") · [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.") | Merge different outcomes and surface conflicting edits to one outcome. |
| [4D · Agent collaboration](editor.md#task-4d "Review an edit with evidence and control its approval and undo.") | [Release blocked](acceptance.md#release-gap "The current build and validator exclude agent access") | [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") · [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.") | Map session permissions, tools and skills. Verify the same task through both routes. |

**Parallel work**

- After [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types."), begin the reader portion of [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source."). After [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references."), check interrupted saves for [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.").
- [3C · Experience review](editor.md#task-3c "Compare what people can do after success, cancellation and expiry.") and [3D · Live file updates](editor.md#task-3d "Show the latest valid saved change at the current visit.") can proceed independently.
- Start the engine work for reuse and collaboration alongside editor work as its inputs become available. Agree on asset exports across [4A · Assets and media](editor.md#task-4a "Reuse imported assets and replace a source without replacing the element.") and [4B · Design packages](editor.md#task-4b "Reuse a verification Flow and a design system across projects."). Verify the integrated experience in the editor after [3B · Three editing modes](editor.md#task-3b "Keep the same visit selected across Scenario, User Flow and Flow."). When two changes touch the same file, agree on boundaries and a shared example first.

<a id="baseline"></a>

## Evidence by revision

We compared code, documentation and Git history on 2026-12-16. App verification and new performance measurements are pending.

| Baseline | Evidence | Next check |
| --- | --- | --- |
| [Development baseline 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "The develop commit with the six decisions") | [Changes since the previous baseline](https://github.com/taeyoon0137/project-stellar/compare/58976e0494892bacbbf9019d1a6015963d0dbff8...94b7dce505b5859e0f3fb437467ee121daf576f5 "Documentation and contribution tooling changes") cover documentation and development practices. The [app window](../../apps/macos/Stellar/AppDelegate.swift "The shell creates an empty window with a title") remains empty. | Separate reusable code from [new work](implementation.md#new "Checks needed for the specification and editor"). |
| [Engineering record](implementation.md#coverage "Task ledger and breakdown by phase") | Of 1,160 rows, 814 have verification records, 218 meet some requirements, 73 have not started and 55 are blocked. | Review [exceptions](implementation.md#exceptions "Limits on earlier UI, storage and release evidence"). One passing row cannot establish a complete journey. |
| [Local integration history](../design/product-plan.md#integration-notes "Identify the local revision and retrieve measurements") | The integration branch has 77 commits outside the baseline and includes six of ten earlier work streams. The [other four branches](../design/product-plan.md#branches "Changes to compare across branches") also remain outside the baseline. | Compare the fork points and changes in [1B · Pending changes](engine.md#task-1b "Compare source, cache, editing and resolved values with the shared baseline."). If local history is unavailable, leave this unverified. |
| [Earlier performance records](../design/product-plan.md#stage-5 "Sources for large edits, Variant switching and Pan") | Development hardware, builds and replay coverage vary. | Fix the comparison conditions in [1D · Measurement baseline](engine.md#task-1d "Separate input, storage and external refresh timings."). |

<a id="review"></a>

## Review and approval by pull request

The 17 tasks above describe outcomes and dependencies. **Each implementation PR owns [one leaf row in the work tables](weights.md#selection "Choose an existing unit or agree on a split before implementation").** For example, choose one row under [live file updates](editor.md#task-3d "The latest valid save and the designer’s editing state"). Review its behavior, failure cases, documentation and evidence together. Keep follow-up commits in that PR.

Review the roadmap itself, revisions to it and investigations as [support work](coverage.md#support "Decisions and evidence that earn no product credit"). A document can define several tasks without changing their implementation status.

- Prepare the [review material](coverage.md#report "Scope against the baseline, evidence and next pass condition") and [PR body](../../.github/pull_request_template.md "Where to record the decision, rationale and verification"). Share the base and head commits, file diffs, prerequisites and remaining limits.
- When the owner approves an item, push only the reviewed change, open its PR and squash it into `develop`. Honor narrower approvals. Merge approved prerequisites in order. If the change needs an unapproved prerequisite, hold the affected item.
- Recheck the diff and verification results after approval. If the reviewed content changes or a check fails, hold the merge and report the difference and reason. [Releases and history rewrites](../../README.md#workflow "Actions requiring separate approval") remain outside item approval.

<a id="resume"></a>

## Starting or resuming work

- **Start now** with a task from the [parallel review](#first "Shared example and four starting points"). Compare the baseline with the current branch, local files and unmerged work. State whether the change affects shared verification or just the sign-up cancellation path.
- Pick an expected behavior and a failure to prevent from the [task and its dependencies](#dependencies "Task details and starting evidence"). If the [engineering plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#12-원자적-작업-패키지-규칙 "Scope and evidence for implementation tasks") has no matching row, define the new work and its prerequisites first.
- Record results under the same task in both languages. Check off **only the verified behavior** and link the report or merged PR. Keep partial, unmerged and unverified work open with a next action. Follow the [contribution workflow](../../README.md#workflow "Approvals for commits, pushes, pull requests and merges").

| Record | Include in the handoff |
| --- | --- |
| Location | Named task link, baseline and working commits, branch, relevant files and PR, outstanding changes |
| Observation | Device, build, inputs, call and visit selected, expected and observed results, evidence and untested conditions |
| Agent support | [Feature updates](acceptance.md#feature-updates "Check tools, permissions, skills and examples together"), unsupported routes and reasons, denial and revocation results |
| Resume point | Risk, required decision or environment, one next action and a condition for stopping |

**Example handoff.** For [1C · Reader compatibility](engine.md#task-1c "Check how each tool reads a component with mixed child types."), the [reader discrepancy](../design/product-plan.md#gap-readers "Constraints in the component detail reader") is visible in source. A shared example has yet to run. Next, read one Frame containing Text and Image with the project reader, CLI and MCP. If a child ID is missing, record the input and where the results first diverge.

<a id="optional"></a>

## Optional capabilities

The [technical roadmap](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#42-roadmap "Technical scope of additional tools and platform support") includes a built-in terminal, PNG and SVG export, plugins, implementation code generation and a dedicated advanced Git interface. The first design task can proceed without them. **Using** images and vectors and reviewing basic Git changes remain essential. Agents can read and explain a design independently of code generation.

<a id="later"></a>

## Later decisions

[Windows support](../adr/ADR-0006-windows-support-deferred.md#decision "Deferred platform scope and shared core requirements") remains deferred. [Publishing a stable format](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#35-file-format-publication-roadmap "Compatibility and conformance needed for publication") and [API key connections](acceptance.md#policy "Installed CLI connections and open policy questions") require their own decisions. Assess the [release scope and product goals](acceptance.md#release "Compare launch requirements with full product acceptance") separately.
