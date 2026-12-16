# Editing and reviewing a product experience

**English** · [한국어](editor.ko.md "편집과 협업 작업을 한국어로 읽기") · [Roadmap dependencies](README.md#dependencies "Find work that can proceed in parallel")

Use [the sign-up and account recovery example](../design/product-plan.md#acceptance "Compare two callers of the same PASS identity check") with fictitious input. The paths describe a design exercise. No live identity check is required.

**First hands-on review.** Starting in a new Git project, a designer can define a Flow before drawing screens, edit only the return from cancellation, recover the work and verify it again without a terminal or a finished example. The editor must also pick up a change saved by someone else. This review can proceed without an agent. The [initial release](acceptance.md#policy "Scope of in-app agents and external clients") requires an in-app agent, external MCP access and task skills usable through both routes.

Each row defines one implementation PR with a [weight of W × D](weights.md#scale "Workload and difficulty for one reviewable outcome") and a check for [agent support](acceptance.md#feature-updates "Update tools, permissions and skills in the same PR").

<a id="evidence"></a>

**Evidence at [develop · 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "Source revision used for this review").** The [macOS shell](../../apps/macos/Stellar/AppDelegate.swift "Inspect the app window and menu") opens an empty window by [design decision](../adr/ADR-0098-shell-ui-reset.md#decision "See which UI was removed and which core work remains"). The checks below are open. In both editions, link the [task report](../task-reports/ "Find the verification report for the assigned task") or reviewed change beneath each check with the tested revision, environment, observed result and remaining gaps. The older reports describe individual parts.

## Design and revisit a task

<a id="task-3a"></a>

### [3A · Edit a sign-up screen](../design/product-plan.md#task-3a "Basic editing, saving and reopening in the app")

Requires the product owner’s direction on screen design, [consistent screen results](engine.md#task-2c "Compare layout, drawing and hit testing") and [recovery of one edit](engine.md#task-2e "Recover related files together"). The [selection report](../task-reports/XII.10.3.md "Review the scope of the Rust selection checks") covers core hit selection. Native input still needs verification.

- [ ] Create and reopen a Git project. On the sign-up screen, place two instances of an input component and a separate instruction. Select, move and resize each, then change spacing and style. Click the same point before and after hiding an item and compare the selection with the engine result.
- [ ] Enter “인증을 다시 시도해 주세요” using Korean text composition. Move focus by keyboard. Each syllable appears once in the intended field. Verify every exposed action and record any that have no effect.
- [ ] Override one instance, undo and redo. Save, reopen and select the same instance again. Compare its bounds, text, style and layout with the saved design. The shared definition and the other instance stay unchanged. Interrupt a save in a disposable copy and check for a complete recoverable revision.

**Keep** the file diff, instance and definition IDs, input sequence and reopened result. Flag a change in instance bounds, a lost character or a mixed revision.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-3a-1"></a>[3A.1 · Project creation](#task-3a "Review prerequisites and the full journey for Project creation") | Create an empty Git project and reopen it from the app. | 5 | 3 | Native folder access and Git | Reopen the initial revision. Cancelling creation leaves the chosen folder intact. |
| <a id="unit-3a-2"></a>[3A.2 · Screen composition](#task-3a "Review prerequisites and the full journey for Screen composition") | Place two instances of one input component and a separate instruction on a screen. | 5 | 2 | Canvas and document identities | Reopen and check for two instance IDs, one shared definition and independent text. |
| <a id="unit-3a-3"></a>[3A.3 · Selection and geometry](#task-3a "Review prerequisites and the full journey for Selection and geometry") | Move and resize the selected element. Hidden elements cannot intercept clicks. | 5 | 2 | Pointer input and hit testing | Click the same point before and after hiding. Both targets must match the engine. |
| <a id="unit-3a-4"></a>[3A.4 · Layout and style](#task-3a "Review prerequisites and the full journey for Layout and style") | Change spacing and style on a selected object and preserve both on save. | 5 | 2 | Editing and layout in the app | Reopen and compare bounds and style. Unrelated objects must retain their values. |
| <a id="unit-3a-5"></a>[3A.5 · Text and focus](#task-3a "Review prerequisites and the full journey for Text and focus") | Commit composed Korean text once in the intended field when moving focus by keyboard. | 5 | 3 | System text input and focus | Type the sample, move focus and reopen. No syllable is missing, duplicated or moved. |
| <a id="unit-3a-6"></a>[3A.6 · Instance overrides](#task-3a "Review prerequisites and the full journey for Instance overrides") | Change one instance and allow undo and redo without modifying the shared component. | 5 | 2 | Canvas and edit history | After redo and reopen, only that instance has the new text or style. |
| <a id="unit-3a-7"></a>[3A.7 · Save recovery](#task-3a "Review prerequisites and the full journey for Save recovery") | Restore a complete editable revision after an interrupted app save. | 5 | 3 | App restart and durable state | Stop a save in a copy. Reopen, edit and save without mixing revisions. |
| <a id="unit-3a-8"></a>[3A.8 · Canvas responsiveness](#task-3a "Review prerequisites and the full journey for Canvas responsiveness") | Meet the [app budgets](acceptance.md#performance "Input, GPU and frame budgets") during large edits, Variant switches and pan. | 5 | 3 | Native input and GPU scheduling | Replay each gesture on the reference setup. Match full rendering and check timings separately. |

<a id="task-3b"></a>

### [3B · Edit the same visit in three modes](../design/product-plan.md#task-3b "Start with a Flow and follow a single edit across modes")

Requires [path editing](engine.md#task-2b "Resolve the call and the visit"), [navigation](engine.md#task-2d "Trace a definition and its uses") and [basic editing](#task-3a "Edit a screen and reopen it"). Existing [View placements](../task-reports/IX.7.9.md "Review shared definitions and runtime placements") share a definition. Their [session-only IDs](../../crates/document/src/view_variant/presentation.rs "Inspect PresentationId and its storage boundary") cannot identify a saved visit.

- [ ] Start with sign-up and account recovery calling the same verification Flow. Leave one outcome undecided and save before adding screens. Connect each return to its caller, then distinguish the open outcome from a broken reference.
- [ ] In Scenario, select the second visit to sign-up after cancellation. Switch to User Flow and Flow. Check the branch and call site, then switch back. The Git diff must stay unchanged.
- [ ] Edit the cancellation message. Undo in another mode, redo and reopen. Repeat starting from each mode. The first visit, expiry, account recovery and shared verification definition stay intact.
- [ ] Rename the shared Flow and follow its uses back to both callers. A diagnostic for a deliberately broken reference leads to the affected call. If the edit could affect either a branch or the shared definition, wait for the designer's choice.

**Keep** the call, outcome, visit and screen for each selection, the diff after switching modes and the diff after editing.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-3b-1"></a>[3B.1 · Flow before screens](#task-3b "Review prerequisites and the full journey for Flow before screens") | Create both callers and their returns before adding screens. Preserve an undecided outcome. | 5 | 2 | Flow editing and persistence | Reopen, attach screens and follow each return. Only a broken reference reports an error. |
| <a id="unit-3b-2"></a>[3B.2 · Visit across modes](#task-3b "Review prerequisites and the full journey for Visit across modes") | Keep the same call, branch and visit while switching between Scenario, User Flow and Flow. | 5 | 2 | Three views of one selection | Round-trip from the second visit. The selection stays put, the diff stays empty and mode switches meet the app budgets. |
| <a id="unit-3b-3"></a>[3B.3 · Edit across modes](#task-3b "Review prerequisites and the full journey for Edit across modes") | Apply a change to one visit from any mode. Ask before changing an ambiguous target. | 5 | 2 | Shared edit history and scope | Undo elsewhere, redo and reopen. Only the chosen cancellation message differs. |
| <a id="unit-3b-4"></a>[3B.4 · Find a call](#task-3b "Review prerequisites and the full journey for Find a call") | Navigate from a definition or diagnostic to the exact use in the editor. | 5 | 2 | Editor navigation and references | Rename verification and find both callers. Break one reference and locate only the affected call. |

<a id="task-3c"></a>

### [3C · Compare outcomes in preview](../design/product-plan.md#task-3c "Review messages, retained input, focus and accessible behavior")

Requires [the linked paths](#task-3b "Follow the same visit in all modes"). The [preview engine](../../crates/prototype/src/presentation.rs "Inspect the fixed View and target environment") opens one View at a time. The [preview report](../task-reports/XXX.4.3.md "Read the limits of the headless preview checks") covers isolated state within that scope.

- [ ] Define the expected focus and reading order for each return. Preview success, cancellation and expiry from identical starting input. Success advances, cancellation preserves the form, and expiry offers a retry. Follow retry through to success.
- [ ] Repeat at a narrow and a wide size for each supported target. Record which choices are visible, which control receives focus and what a screen reader can identify. Mark unsupported behavior explicitly.
- [ ] Exit preview and start the other caller. Transient input, focus and playback state must not leak across runs or appear in the saved design.

**Keep** expected and observed paths by size and target, including retained values, accessible names, focus and the unchanged source diff.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-3c-1"></a>[3C.1 · Outcome preview](#task-3c "Review prerequisites and the full journey for Outcome preview") | Preview the design’s success, cancellation and expiry paths from the same input. | 5 | 2 | Preview and path state | Success advances, cancellation keeps entries and retry after expiry can succeed. |
| <a id="unit-3c-2"></a>[3C.2 · Accessible choices](#task-3c "Review prerequisites and the full journey for Accessible choices") | Expose the expected choices, focus order and accessible names at supported sizes. | 5 | 3 | Platform accessibility and layout | Compare keyboard and screen reader results at two widths. Identify unsupported cases. |
| <a id="unit-3c-3"></a>[3C.3 · Preview isolation](#task-3c "Review prerequisites and the full journey for Preview isolation") | Discard temporary input, focus and playback when a preview ends. | 3 | 2 | Preview lifetime and document state | Switch callers after exit. No state transfers and the source diff is empty. |

<a id="task-3d"></a>

### [3D · Continue after an external save](../design/product-plan.md#task-3d "See a changed message without losing the active visit")

Requires [a selected visit](#task-3b "Select the return after cancellation") and [file watching](../../crates/runtime/src/app/autosave/external.rs "Inspect how the runtime groups source changes"). The [reload report](../task-reports/XIII.3.1.md "Review the earlier clean-window reload case") leaves visible changes and selection continuity unverified.

- [ ] Edit only the sign-up cancellation message and save in Stellar. Inspect what changed in Git. Leave that visit selected at a known zoom.
- [ ] From another editor, save a different message at the same location. The new text and a brief indication of its location appear without a refresh, commit or connected session. Preserve selection and zoom. Leave an unknown author unattributed.
- [ ] Continue typing there, save and reopen. The edit starts from the new text. The indicator leaves no trace in the project. The app’s own save and reloading identical content produce no repeated alerts.

**Keep** the external save time, first visible update time, selected visit and before/after diff. A file event alone leaves this check open.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-3d-1"></a>[3D.1 · Visible external save](#task-3d "Review prerequisites and the full journey for Visible external save") | Display the latest valid saved text and mark its location briefly. Preserve selection and zoom. | 5 | 3 | File events and canvas updates | Save externally with no agent connected. Time the visible change without refresh and leave an unknown author unnamed. |
| <a id="unit-3d-2"></a>[3D.2 · Continue editing](#task-3d "Review prerequisites and the full journey for Continue editing") | Continue typing from the externally saved version. Keep change indicators out of the project. | 5 | 3 | Reload and local save ordering | Save and reopen. Both text edits survive. Saving identical content or receiving the app’s own event adds no alert. |

## Reuse designs and edit together

<a id="task-4a"></a>

### [4A · Reuse assets and replace media](../design/product-plan.md#task-4a "Separate direct values, named tokens and reusable resources")

Requires [resolved screen properties](engine.md#task-2c "Compare final values and their origins") and rules for asset references. The [catalog](../../crates/assets/src/catalog.rs "Inspect asset identity and content hashes") separates identity from content. The [import policy](../../config/asset-import.yaml "Review known image formats and binary fallback") and [import report](../task-reports/XIII.5.7.md "Check what the media policy establishes") give no playback evidence.

- [ ] Change two equal literal fills together, then change just one. The other keeps its value. Bind two uses to a named token and verify that edits reach its linked uses. No token hierarchy is required.
- [ ] Import an SVG and reuse it immediately without a token. Move the asset between folders, remove both placements and reopen. It remains available. An inline vector enters the shared catalog only on explicit registration.
- [ ] Replace the SVG with a PNG on one element. Retain the element, geometry and whole-image action. Identify any lost region actions before applying the change. Check the result for web, iOS and Android and record any unsupported cases.
- [ ] Compare a sound triggered by a Flow with a video that has visible controls. Verify playback and control behavior separately. Audio alone adds no empty screen element.

**Keep** asset, element and token references before and after replacement, the catalog after reopening and a list of preserved or lost actions by target.

The [initial release](acceptance.md#release "Basic reuse and restoration in a fresh worktree") requires [4A.1 · Direct fills](#unit-4a-1 "Review the acceptance condition and check for direct fills") through [4A.3 · Imported assets](#unit-4a-3 "Review the acceptance condition and check for imported assets"). [Product acceptance](acceptance.md#product "Full experience including packages and media") also requires [4A.4 · Inline vectors](#unit-4a-4 "Review the acceptance condition and check for inline vectors") through [4A.7 · Video controls](#unit-4a-7 "Review the acceptance condition and check for video controls").

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-4a-1"></a>[4A.1 · Direct fills](#task-4a "Review prerequisites and the full journey for Direct fills") | Edit selected equal fills together without creating a persistent link. | 5 | 2 | Selection and property editing | Change both fills, then only one. The other keeps the previous value. |
| <a id="unit-4a-2"></a>[4A.2 · Token references](#task-4a "Review prerequisites and the full journey for Token references") | Bind a named token without requiring a hierarchy. Update only linked uses. | 3 | 2 | Token lookup and invalidation | Change a token used twice. An equal literal stays unchanged. |
| <a id="unit-4a-3"></a>[4A.3 · Imported assets](#task-4a "Review prerequisites and the full journey for Imported assets") | Reuse an imported image or SVG without a token. Folder changes preserve references. | 5 | 2 | Asset catalog and placements | Move the asset, remove both placements and reopen. The catalog still offers the asset. |
| <a id="unit-4a-4"></a>[4A.4 · Inline vectors](#task-4a "Review prerequisites and the full journey for Inline vectors") | Keep a drawn vector local until the designer registers it as an asset. | 5 | 2 | Vector editing and registration | Inspect the catalog before and after registration. Only the registered vector is reusable there. |
| <a id="unit-4a-5"></a>[4A.5 · Replace media](#task-4a "Review prerequisites and the full journey for Replace media") | Preserve the element, bounds and whole-image action. Show any region actions at risk before applying. | 5 | 2 | Media editing and target behavior | Cancel the switch to PNG, then apply it. Check the same ID and retained actions for web, iOS and Android. |
| <a id="unit-4a-6"></a>[4A.6 · Sound in a Flow](#task-4a "Review prerequisites and the full journey for Sound in a Flow") | Play a sound from a Flow without introducing an empty visual element. | 5 | 3 | Media playback and Flow lifetime | Trigger audio and end preview. Playback stops and screen geometry is unchanged. |
| <a id="unit-4a-7"></a>[4A.7 · Video controls](#task-4a "Review prerequisites and the full journey for Video controls") | Show and operate the video controls defined in the design. | 5 | 3 | System playback and visible controls | Play and pause in preview. The picture and control state follow both actions. |

<a id="task-4b"></a>

### [4B · Share verification and a design system across projects](../design/product-plan.md#task-4b "Check public boundaries, version changes and rollback")

Requires [Flow sources](engine.md#task-2a "Read and preserve definitions"), [path resolution](engine.md#task-2b "Follow each caller"), [screen results](engine.md#task-2c "Resolve local overrides"), [reference lookup](engine.md#task-2d "Trace dependent definitions") and asset publication rules. The [library report](../task-reports/XV.5.1.md "Review read-only resources and versioned keys") covers components and tokens. The [export reader](../../crates/project/src/library_exports.rs "Inspect the resource types and missing external references") still lacks a complete dependency list.

- [ ] Expose a verification Flow and screen from one project and an input component, token and asset from another. In a consuming project, connect both callers. Cancellation returns to the correct caller. Following a definition leaves its source read-only and private items unavailable for direct use.
- [ ] Open a fresh worktree at the locked versions. Account recovery and sign-up must reproduce their respective outcomes and local overrides even when a newer version exists.
- [ ] Prepare a version that removes a referenced item. Before updating, identify the affected calls, invalid overrides and replacements. Declining leaves the lock intact. After a compatible update, return to the earlier version and compare both paths.

**Keep** both version locks, the impact list and each caller's result after reopening and rollback. Flag any change written into the source packages.

The [initial release](acceptance.md#release "Basic reuse and restoration in a fresh worktree") requires [4B.1 · Library boundaries](#unit-4b-1 "Review the acceptance condition and check for library boundaries") through [4B.2 · Locked restoration](#unit-4b-2 "Review the acceptance condition and check for locked restoration"). [Product acceptance](acceptance.md#product "Full experience including packages and media") also requires [4B.3 · Project exports](#unit-4b-3 "Review the acceptance condition and check for project exports") through [4B.5 · Package updates](#unit-4b-5 "Review the acceptance condition and check for package updates").

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-4b-1"></a>[4B.1 · Library boundaries](#task-4b "Review prerequisites and the full journey for Library boundaries") | Expose public components and tokens as read-only definitions. Keep overrides local. | 3 | 2 | Published definitions and overrides | Override one instance. The library diff stays empty and private items cannot be selected directly. |
| <a id="unit-4b-2"></a>[4B.2 · Locked restoration](#task-4b "Review prerequisites and the full journey for Locked restoration") | Restore the selected library versions and local uses in a fresh worktree. | 5 | 3 | Git dependencies and cache recovery | Remove the cache and reopen with a newer release available. The locked result and overrides match. |
| <a id="unit-4b-3"></a>[4B.3 · Project exports](#task-4b "Review prerequisites and the full journey for Project exports") | Publish a Flow, screen and design assets with their required references. Preserve private boundaries. | 3 | 2 | Cross-project references | Follow each public definition. A missing dependency identifies its use. Private items stay unavailable for direct use. |
| <a id="unit-4b-4"></a>[4B.4 · Combine packages](#task-4b "Review prerequisites and the full journey for Combine packages") | Connect a verification package and a design system to the same project at locked versions. | 5 | 3 | Two packages and caller resolution | Reopen and cancel from both callers. Each returns correctly with local overrides intact. |
| <a id="unit-4b-5"></a>[4B.5 · Package updates](#task-4b "Review prerequisites and the full journey for Package updates") | Show broken uses and invalid overrides before updating. Support refusal and rollback. | 5 | 3 | Version locks and restoration | Decline a removal, apply a compatible version and revert. Compare both locks and paths. |

<a id="task-4c"></a>

### [4C · Merge independent edits and protect local work](../design/product-plan.md#task-4c "Review Git changes, conflicts and incomplete external saves")

Requires [reference lookup](engine.md#task-2d "Identify objects touched by each edit") and [recovery](engine.md#task-2e "Keep related changes together"). The [semantic comparison report](../task-reports/XIV.3.1.md "Review the object index used for Git comparisons") covers stable IDs. The [object list](../../crates/semantic-diff/src/snapshot.rs "Inspect which kinds participate in a semantic diff") lacks Flow calls and outcomes.

- [ ] In a disposable Git worktree, edit both cancellation and expiry. Stage only cancellation and its required companion changes. Confirm expiry stays unstaged. Repeat the two edits in separate worktrees. Merge and reopen. Both edits survive. For conflicting edits to the same outcome, inspect both alternatives and their sources at the conflict. Choose one, save and reopen. Verify that the chosen outcome and all independent edits remain.
- [ ] Interrupt a save across multiple files with a broken reference. Show its location and retain the last valid view. Repair the reference, then repeat rapid saves and a branch switch. The final valid change appears even after a full queue, without another save.
- [ ] Change a shared definition while an instance is offscreen. Locate its affected uses without an automatic jump. During a gesture, defer reconciliation. Keep independent edits and pause autosave when local and external changes disagree on the same property.

**Keep** staged, merged and reopened diffs, conflict choices and missed or duplicate updates against the [external change rules](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#225-external-file-changes "Compare saved files with the last valid state and unsaved edits").

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-4c-1"></a>[4C.1 · Git project access](#task-4c "Review prerequisites and the full journey for Git project access") | Clone a project or connect an existing empty remote without overwriting local work. | 5 | 3 | System Git and filesystem access | Open the clone and verify its origin. A refused connection leaves the project unchanged. |
| <a id="unit-4c-2"></a>[4C.2 · Review changes](#task-4c "Review prerequisites and the full journey for Review changes") | Identify the caller, outcome and property behind each design change. | 3 | 2 | Object index and semantic diff | Edit cancellation and expiry. The comparison distinguishes both changes even on one screen. |
| <a id="unit-4c-3"></a>[4C.3 · Partial staging](#task-4c "Review prerequisites and the full journey for Partial staging") | Stage or unstage one outcome and its required changes together. | 5 | 3 | Git index and design references | Stage cancellation, inspect the index and unstage. Expiry never enters the index. |
| <a id="unit-4c-4"></a>[4C.4 · Commit and push](#task-4c "Review prerequisites and the full journey for Commit and push") | Publish the reviewed staged change while preserving unstaged work. | 5 | 3 | Git history and remote rejection | Push to a disposable remote. Verify the exact revision. A rejected push keeps the local commit. |
| <a id="unit-4c-5"></a>[4C.5 · Merge choices](#task-4c "Review prerequisites and the full journey for Merge choices") | Merge independent outcomes and show both sources for incompatible edits. | 5 | 3 | Git merge and conflict recovery | Merge separate worktrees, resolve conflicting cancellation copy and reopen. The chosen copy and expiry survive. |
| <a id="unit-4c-6"></a>[4C.6 · Incomplete saves](#task-4c "Review prerequisites and the full journey for Incomplete saves") | Keep the last valid view while locating an incomplete external write. Resume after repair. | 5 | 3 | Multiple files and watcher events | Break a reference during a write and repair it. No partial revision appears between valid views. |
| <a id="unit-4c-7"></a>[4C.7 · Rapid changes](#task-4c "Review prerequisites and the full journey for Rapid changes") | Converge on the last valid source after bursts and branch switches. | 5 | 3 | Backlog and event ordering | Overflow the queue and switch branches. The final edit appears once without another save. |
| <a id="unit-4c-8"></a>[4C.8 · Concurrent local edits](#task-4c "Review prerequisites and the full journey for Concurrent local edits") | Reconcile after the gesture. Preserve independent edits and pause autosave on conflicted properties. | 5 | 3 | Concurrent input and autosave | During a drag, change a shared definition externally. Find offscreen uses without a viewport jump and compare both edits. |

<a id="task-4d"></a>

### [4D · Edit the same design with an in-app agent and an external MCP client](../design/product-plan.md#task-4d "Use a shared skill to check lookup, proposals, approvals and undo")

Requires [design lookup](engine.md#task-2d "Find the selected call and its source"), [recovery](engine.md#task-2e "Recover an applied edit") and agreed session permissions. The [attached bridge](../../crates/mcp-core/src/attached.rs "Inspect the three attached edit tools") can begin, propose and complete edits. The [integration report](../task-reports/XXIX.3.1.md "Review runtime integration and remaining shell work") leaves the in-app approval experience open. Use the [installed CLI policy](../adr/ADR-0005-agent-tool-layers.md#decision "Review the current connection policy") until API key handling, transmission and consent are decided.

- [ ] Start an in-app session and connect an external client separately at the same project revision. In both, find the skill for reviewing a cancellation path. Compare its lookup and proposal steps with the MCP tool list and input schemas for each session. Reading or installing a skill must grant no additional access.
- [ ] Select the return after sign-up cancellation in the app and specify the same visit externally. Ask whether the form retains its entries. Given equivalent permissions, both answers must cite the same caller, outcome and return state. Compare each with a fresh read of the source or its JSON or YAML handoff. An undecided outcome must remain open.
- [ ] Confirming an in-app session must convey neither consent nor selection data to the external client. Refuse reads before approving an external connection to the app. For each connection, deny proposals with read access alone. With proposal access, review affected paths and reject or cancel the request. Late approval must have no effect.
- [ ] With the app closed, use [read-only MCP](../../crates/mcp-core/src/server.rs "Inspect the headless and attached session paths") to query and validate only the saved version of the fixed, trusted project. Expose neither a live selection nor write tools. Deny tool calls on an untrusted project.
- [ ] Use identical copies of the source, one per connection. Approve only the sign-up cancellation message edit in each. Compare affected paths and saved file diffs. Block an unrelated write or Git action. End the session. Release locks, outstanding approvals and session permissions. Keep applied edits traceable, including interrupted work.
- [ ] Review and revert the approved change. If the designer has edited that property since, ask which change to restore before overwriting anything. Verify that the account recovery path remains unchanged.
- [ ] Apply the [feature update criteria](acceptance.md#feature-updates "Update and check MCP and skills with the feature") to retry after expiry. When this path becomes queryable, update the MCP inputs, results and skill example in the same change and exercise it through both connections. Report unsupported behavior on older versions. Treating a retry as cancellation or editing the wrong visit fails this check.

**Keep** the app, bridge and skill versions, tool list and grants per connection, call and visit evidence, rejection results, lock release and the final diff. Exclude credentials and private input.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload") | [D](weights.md#scale "Difficulty") | Estimate basis | Verification |
| --- | --- | ---: | ---: | --- | --- |
| <a id="unit-4d-1"></a>[4D.1 · In-app session](#task-4d "Review prerequisites and the full journey for In-app session") | Connect the selected project and visit to an installed, signed-in CLI with consent. | 5 | 3 | App and CLI session lifetime | Decline once, then connect and disconnect. Editing and external updates still work without the agent. |
| <a id="unit-4d-2"></a>[4D.2 · External MCP consent](#task-4d "Review prerequisites and the full journey for External MCP consent") | Grant and revoke each external connection separately by project. | 5 | 3 | Independent client permissions | Approve only the app. External reads and selection access fail before their own grant and after revocation. |
| <a id="unit-4d-3"></a>[4D.3 · MCP without the app](#task-4d "Review prerequisites and the full journey for MCP without the app") | Limit queries and validation to the designated trusted project’s saved state. | 5 | 3 | Process and project trust | Check saved content with the app closed. Refuse writes, live selection and untrusted projects. |
| <a id="unit-4d-4"></a>[4D.4 · Evidence for a visit](#task-4d "Review prerequisites and the full journey for Evidence for a visit") | Return the same evidence through the app and attached MCP for the same authorized visit. | 5 | 3 | Session context and source lookup | Compare retained input and caller with the source or handoff. Leave undecided outcomes open. |
| <a id="unit-4d-5"></a>[4D.5 · Proposal review](#task-4d "Review prerequisites and the full journey for Proposal review") | Show affected paths before approval and prevent rejected or expired proposals from applying. | 5 | 3 | Session grants and stale approvals | Deny a proposal with read access. Reject or cancel an allowed proposal. A late approval writes nothing. |
| <a id="unit-4d-6"></a>[4D.6 · Approved edit](#task-4d "Review prerequisites and the full journey for Approved edit") | Apply only the approved property. Retain attribution and release locks and grants even on interruption. | 5 | 3 | Editing, cancellation and recovery | Compare separate copies from both routes. The same cancellation text changes. Unrelated writes and Git operations fail. |
| <a id="unit-4d-7"></a>[4D.7 · Undo agent edits](#task-4d "Review prerequisites and the full journey for Undo agent edits") | Revert an applied edit while preserving subsequent work by the designer. | 5 | 3 | Edit provenance and conflicting changes | Edit the same property again. Restoration waits for a choice and leaves account recovery intact. |
| <a id="unit-4d-8"></a>[4D.8 · Shared task skills](#task-4d "Review prerequisites and the full journey for Shared task skills") | Resolve current guidance and permitted tools from both routes without expanding access. | 5 | 3 | Skills and live tool discovery | Compare retry inputs to the tool list after a version or grant change. Unsupported requests cannot edit cancellation. |
| <a id="unit-4d-9"></a>[4D.9 · Skill installation](#task-4d "Review prerequisites and the full journey for Skill installation") | Show the destination and version before installing, updating or removing an external skill. | 5 | 3 | Filesystem ownership and local changes | Update and remove a skill. Only unchanged copies installed by Stellar can be replaced or removed. |
| <a id="unit-4d-10"></a>[4D.10 · Editing while streaming](#task-4d "Review prerequisites and the full journey for Editing while streaming") | Keep the canvas responsive while an agent streams a reply. | 5 | 3 | Concurrent streaming and rendering | Repeat the [performance review](acceptance.md#performance "App timings and streaming load") during a response. Check input and memory limits. |
| <a id="unit-4d-11"></a>[4D.11 · Release integration](#task-4d "Review prerequisites and the full journey for Release integration") | Align the candidate app, build configuration and validator with the required agent access. | 5 | 3 | Candidate build and runtime access | Verify the panel, MCP and skills. The [release check](acceptance.md#release-gap "Current blockers and evidence") must catch missing features and unauthorized access. |
