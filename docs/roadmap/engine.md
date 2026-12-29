# Design specification and shared engine

**English** · [한국어](engine.ko.md "설계 규격과 공통 엔진 국문판") · [Roadmap](README.md#first "Which reviews can start now")

**Start with a question.** Where does someone go after cancelling identity verification during sign-up, and what happens to their entries? Ask again for account recovery. A single verification Flow should support both answers. Use the [shared design example](../design/product-plan.md#acceptance "Expected outcomes for sign-up and recovery") throughout.

The starting points below come from source and records at [develop · 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "Revision reviewed before starting the engine work"). Local results below identify the inputs checked so far. Use synthetic data in disposable projects. Keep the expected path separate from the output being assessed. See the [draft review](draft-review.md#summary "Which parts of the unmerged work can be carried forward") for reuse decisions. The [additional release rows](weights.md#revision "Scope and prerequisites") are part of the revised baseline. See [PR evidence](coverage.md#features "Merge commits, observations and remaining checks") for the merged changes and follow-up checks.

Each row maps to one PR, and only rows with [workload and difficulty estimates](weights.md#scale "How to calculate points for implementation work") count toward product progress.

<a id="evidence"></a>

**Design each operation with its tools.** Define [in-app and external support](acceptance.md#feature-updates "Keep calls, permissions and skills current") alongside example inputs, outcomes and unsupported cases. For example, both routes must cite the same evidence for a caller’s return point given the same call ID and revision. Until an app connection exists, record only what the saved source can establish.

**Where to record results** · Under the relevant heading in both editions, link the [task report](../task-reports/ "Reports for assigned implementation tasks") for the assigned work or the reviewed change if no task has been assigned. Include revision, input, conditions, expected and observed results, and the next unresolved case. The reports linked below provide historical context. Preserve their original findings.

## Reviews that can run in parallel

<a id="task-1a"></a>

### [1A · Describe a journey before drawing screens](../design/product-plan.md#task-1a "Scope of the design specification")

Start with the [Flow definitions](../design/flow.md#definitions-from-flow "Calls, outcomes and execution lifetime"). The [existing format examples](../task-reports/XXVIII.2.1.md "Scope of the synthetic file examples") cover file validity. The caller's experience needs its own expected results.

- [ ] Follow [the design process in Flow](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/05-composition.md#59-how-design-proceeds "Discover Flow boundaries from one or more Scenarios") as one possible route. Write separate Scenarios for successful sign-up, cancellation and expiry with retry. Overlay only the sign-up Scenarios, then compare with account recovery to find the reusable PASS verification step. Keep the original observations for comparison after extraction.
- [ ] Write a small, human-readable project example with a shared verification Flow. For each caller, list the entry, actions, outcome, destination and retained input. Include a step without a screen. Mark the expiry message as undecided and separately break a reference.
- [ ] Trace a return and a second Completion in one execution. In the [payment and upload examples](https://github.com/taeyoon0137/flow/blob/1f990aedf9821aadb92403b947be8a5f987d7f7e/docs/en/06-example.md "Compare an invoked fingerprint check with a post opened by Handoff"), let `LockedOut` reach payment through screenless biometric authentication. Fail to open a post after a successful upload. Record which parent receives each Failure and whether it propagates.

**Decision** · Save the expected paths and counterexamples for [2A · Flow sources](#task-2a "Preserve the design through a save"). Keep the task open if the caller is ambiguous, Completion always ends the execution, or an undecided message looks like a broken reference.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-s-flow-examples"></a>[S-flow-examples · Caller examples](#task-1a "Scope and verification · Caller examples") | Keep the original Scenarios for both tasks. Identify the shared Flow, outcome recipients, open choices and broken references. | — | — | Specification examples | Trace a second Completion and both failure paths. Distinguish an undecided message from a missing target. |

<a id="task-1b"></a>

### [1B · Review unmerged changes before adopting them](../design/product-plan.md#task-1b "Decide what to keep, revise or exclude")

The [local integration history](../design/product-plan.md#branches "Integration branch and four outstanding branches") includes six of the ten earlier branches. Compare each candidate with its common ancestor and the integration version. [Text source conversion](../task-reports/V.10.4.md "Scope of the existing multi-file source work") provides the earlier round-trip criteria. File overlap identifies where to look.

- [ ] For `lane/source-io-merge` and `lane/cache-fromtext`, review the shared [save path](../../crates/project/src/document_io/session.rs "Which source files are committed together"). Compare a split View and its component interface after incremental save, merge, interrupted save and reopening with no cache. Check external edits made since opening.
- [ ] Review `lane/edit-inputs` and `lane/final-values` with the cache changes at the [operations boundary](../../crates/ops/src/lib.rs "Shared entry points for queries and edits"). Compare the same binding through normal commands, CLI and MCP. Check that a normal edit cannot invoke external reconciliation. Compare resolved values in queries, layout and drawing.

**Decision** · Record each candidate revision, affected files, observed differences and a reason to keep, revise or exclude it. Withhold changes that lose source data, accept an invalid write or silently change a result. Pass the findings to [2A · Flow sources](#task-2a "Set the storage boundary") and [2C · Screen results](#task-2c "Review resolved values"). This review does not merge branches.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-s-storage-review"></a>[S-storage-review · Branch comparison](#task-1b "Scope and verification · Branch comparison") | Record the evidence for keeping, revising or excluding each candidate. Mark missing comparisons explicitly. | — | — | Review of unmerged work | Compare saves, recovery, writes and queries against the same base. Flag data loss or unauthorized writes before adoption. |

**Local review** · Keep the current implementations. The four original branch names were unavailable locally and on the remote. Each candidate below shares ancestor `58976e04` with `72e0ade8`. The file counts are changes from that ancestor. The linked commits identify related work on `develop`. We did not establish that the candidates were the original branch tips or that every change was integrated.

| Candidate and changed files | Current code to keep | Verification on the local integration tree based on `0879efca` |
| --- | --- | --- |
| Source I/O `f4437c75` · 34 | [Split source and merge handling](https://github.com/taeyoon0137/project-stellar/commit/cc78a855ad9db0d6d05a0f201afd27e9de5534d7 "Source limits and merge corrections") | The merge driver kept both edits to a separate Frame file and both property names in a component interface. After saving, the small Frame moved back into the View. Changing the width binding from 178 to 192 px then changed only the value line in the View. |
| Cache `63a4dac0` · 20 | [Reading from source](https://github.com/taeyoon0137/project-stellar/commit/255550e5dc1766a99f5c2380206e8b256979e134 "Opening a project without cache") | With one of the two files replaced, opening before the journal commit marker restored both originals. Opening with the marker restored both merged files byte for byte. Removing the cache changed only the preview revision. A write based on the old revision failed after external edits to both files. The 196 px width and renamed property survived. |
| Edit inputs `e592a849` · 40 | [Shared binding edits](https://github.com/taeyoon0137/project-stellar/commit/2f598d857f7eb6f70f993e29cb7817b2e77020c2 "Binding commands and input validation") | The [command parser](../../crates/ops/src/mcp_command_input.rs "Binding commands and the external snapshot guard") maps the field input to `EditBinding`. The CLI write and both CLI and MCP dry runs reported the same property change. Both public inputs refused `apply-external-snapshot`. |
| Final values `11c6b542` · 30 | [Resolved bindings](https://github.com/taeyoon0137/project-stellar/commit/cb9a2163c8eb95216ead4c90b6c0617552c8bc77 "Bindings and overrides in queries and exports") | Value lookup, preview bounds and SVG agreed at 178 and 192 px. The full HTML export rejected Text, which it does not support. |

These observations cover the current paths. We did not run the historical candidates or repeat the binding edit in an attached editor session.

<a id="task-1c"></a>

### [1C · Read the same component in every tool](../design/product-plan.md#task-1c "Establish reader compatibility")

The [component reader](../../crates/project/src/document_io/component_source.rs "Frame root and supported children") and the [detail query](../../crates/ops/src/component_source.rs "Read each kind of node and its bindings") accept mixed children under a Frame. Commit `426baa67` removed the Frame-only restriction on children. Read the [component format report](../task-reports/V.10.8.md "Coverage of the component and View codecs") alongside the query results below.

- [x] Start with a Frame-only component. Add Text, Image, a nested instance and a public property one at a time. Include a consuming View, token and asset. Keep the same source revision for each comparison.
- [x] Compare the project reader with [CLI and headless MCP component queries](../guides/stellar-cli.md#query-project-components "List components, then fetch a definition by ID"). Fetch every detail page. Compare IDs, kinds, parents, order and values. Repeat with two definitions sharing a name.

**Decision** · Record the first input each tool rejects, drops or interprets differently, including the source location and diagnostic. A matching list alone leaves detail support open. Pass this table to [2D · Handoff](#task-2d "Repeat the comparisons after editing"). A reproduced mismatch still needs a fix and a repeat comparison.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-s-reader-audit"></a>[S-reader-audit · Reader comparison](#task-1c "Scope and verification · Reader comparison") | Record the first mismatch or evidence of agreement for each reader on the same revision. | — | — | Compatibility review | Add one child type at a time. Compare all pages by ID and locate the first missing or changed child. |

**Local reader results** · The integration tree based on `0879efca` used a project with a consuming View, a token and a PNG asset. At each step, `component-source check` validated each definition. We compared their hashes and the stored IDs, parents, display order, kinds, values and bindings with the full CLI response and every headless MCP page, one node per page. We normalized Frame units for comparison.

| Change to the saved source | Total MCP detail pages | Differences between source, CLI and MCP |
| --- | ---: | --- |
| Card with Frames only | 4 | None |
| Add Text | 5 | None |
| Add Image | 6 | None |
| Add a nested instance | 7 | None |
| Override a public property | 7 | None |
| Name both definitions Card | 7 | None. The two IDs returned 2 and 5 nodes respectively. |
| Keep both names and add the remaining node kinds | 13 | None. The two IDs returned 2 and 11 nodes respectively. |
| Give each Card ten node kinds and have both reference a separate Badge | 24 | None. Each Card returned 11 pages and Badge returned 2. |

<a id="task-1d"></a>

### [1D · Make performance measurements comparable](../design/product-plan.md#task-1d "Choose the conditions for repeating the measurements")

The [core replay runner](../../tools/xtask/src/replay/runner.rs "The final timestamp repeats the scene and graph timestamp") has no GPU submission. Keep [core replay evidence](../task-reports/XVI.2.2.md "What a headless replay measured") separate from the [app measurement interval](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#61-measurement-interval "Receive input through scheduling presentation").

- [ ] For large-container edits, Variant switches and pan, fix the document, active and visible node counts, viewport and input sequence. Record the revision, build, machine, OS, cache state, repetitions and sample count. Define separate intervals for cold opens, first and repeated saves, merges and external saves. For an external save, define the end point now and measure time to the first visible update during the [editor review](editor.md#task-3d "Observe the first visible change after an external save").
- [ ] Compare the full and incremental results for each input before comparing timings. Retain raw samples, percentiles, maxima, excluded samples with reasons and missed updates. Keep render graph time separate from total pan time.

**Decision** · Record which [prior results](../design/product-plan.md#stage-5 "Earlier measurements and final hardware requirements") can be compared and which must be repeated. A changed result invalidates the speed comparison. Use these conditions for [2C · Screen results](#task-2c "Compare equivalent rendering paths"). Headless runs cannot establish app latency.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-s-measurement"></a>[S-measurement · Measurement plan](#task-1d "Scope and verification · Measurement plan") | Specify repeatable inputs, timing boundaries and exclusions for each scenario. Separate core replay from app timings. | — | — | Measurement design | Check the build, cache and results for each comparison. Exclude mismatched results and list runs to repeat. |

**Local integration evidence** · Measurements from a working copy based on [0879efca](https://github.com/taeyoon0137/project-stellar/commit/0879efca6911ae82c4b93789e0b4e3f068e6612f "Base for the local checks") · Apple M3 Max · macOS 27.2.1 · Release replay with a warm cache at 1920×1080. CLI and MCP checks used debug builds. Reference hardware and the regular editor input path remain unverified.

- [S-measurement · Measurement plan](#unit-s-measurement "Local integration evidence") · The integrated macOS measurement build delivered 1,002 local AppKit events each for pan and zoom. Input to submission p99 was 5.238 and 12.531 ms, respectively. Input to presentation p99 was 24.320 and 32.335 ms. Zoom exceeded the 9 ms submission budget. These synthetic runs use placeholder images and wait for one drawable at a time.

After enabling reuse of the draw effects list, the standalone probe replayed the same inputs. For pan and zoom respectively, submission p99 was 0.870 and 2.300 ms and presentation p99 was 19.235 and 16.148 ms. A container motion check was also running, so the difference between runs cannot be attributed to the code change. Zoom graph and command preparation p99 was 2.103 ms, above the 1.25 ms limit.

After the container changes, the standalone AppKit probe replayed 1,002 events each for pan and zoom with no other replay running. Submission p99 was 6.821 and 13.020 ms respectively. Presentation p99 was 24.394 and 32.386 ms. Submission exceeded 10 ms on 7 pan samples and 67 zoom samples. Graph and command preparation p99 was 5.632 and 12.182 ms, both above the limit. All presentation timestamps were available.

On macOS the [presentation script](../../scripts/macos/replay_display.sh "Replay from AppKit receipt to presentation") opens a small measurement window. Replace `zoom` with `pan` to reproduce the pan run. The script builds a separate release executable and leaves the regular app unchanged.

```sh
out="$(mktemp -d)"
cargo run --locked --release -p xtask -- replay record zoom --fixture visible-nodes \
    --size 20000 --seed 1 --samples 1000 --cache warm --out "$out/zoom.replay"
./scripts/macos/replay_display.sh "$out/zoom.replay" "$out/zoom.csv"
```

The CSV columns `app_submit_ns` and `app_presented_ns` measure nanoseconds from receipt of the local event to GPU submission and presentation, respectively. They exclude physical input delivery. A missing presentation timestamp on a measured frame fails the run. Offscreen `replay metal` omits both columns.

## Shared engine work

<a id="task-2a"></a>

### [2A · Reopen a Flow without a screen](../design/product-plan.md#task-2a "Flow storage and version compatibility")

Use the [expected paths](#task-1a "Shared verification and separate callers"), [branch decisions](#task-1b "Which changes are safe to adopt") and [reader comparison](#task-1c "Supported inputs by reader"). The [project decoder](../../crates/project/src/document_io/source_v4/project.rs "Known project paths in decode_files") rejects unknown source paths. A new Flow file needs reader support.

- [ ] Evaluate one readable YAML file per Flow. Save, move and rename a definition, then reopen without a cache. Compare IDs, callers, outcomes and open decisions. Switching views alone must produce no source changes.
- [ ] Extend the [compatibility matrix](../task-reports/XXVIII.2.4.md "Existing version and migration policy") with read, write and migration cases. Open an older project with no Flow and a project with unsupported required data. Compare source hashes before and after a refused write.
- [ ] Start with a [screenless Flow](#unit-2a-1 "Persist one editable definition") and [stable references](#unit-2a-2 "Keep IDs when definitions move"). Use [Actions and contracts](#unit-2a-4 "Model the design behind each visible step") to record a provisional Flow for Actions whose final owner is undecided. Give each Flow one non-nested Feature. Only Flows can be invoked. Keep data formats limited to what changes the experience.
- [x] [Preserve expected paths](#unit-2a-5 "Keep original observations independent of later edits") using references and observable criteria such as order, destination, retained input and retry. Keep task membership and repeated visits distinct. Store each Action, condition and screen definition once. A missing reference must leave the expectation readable.

**Decision** · Record the file changes and resolved calls. Reject lost references, a forced Flow in an older design or any overwrite of unknown required data. Supply the reopened project to [2B · Visits](#task-2b "Choose the intended visit") and [2E · Recovery](#task-2e "Recover a change across multiple files").

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-2a-1"></a>[2A.1 · Screenless Flow](#task-2a "Scope and verification · Screenless Flow") | A readable source preserves a provisional or named Flow, its Feature, entry, calls, outcomes and undecided values before any screen exists. | 3 | 2 | Document model and source I/O | Save and reopen without a cache. Compare both callers and verify that an undecided expiry message survives. |
| <a id="unit-2a-2"></a>[2A.2 · Stable references](#task-2a "Scope and verification · Stable references") | Resolve calls and Action references after a move or rename. Diagnose a missing target at its use. | 3 | 2 | Source paths and reference lookup | Move and rename the shared Flow, then break one reference. Only the broken call should lose its target. |
| <a id="unit-2a-3"></a>[2A.3 · Version compatibility](#task-2a "Scope and verification · Version compatibility") | Older projects open without generating a Flow. Unsupported required data blocks destructive writes and conversions. | 3 | 2 | Reader, writer and version rules | Try reading, saving and converting both versions. Compare hashes after rejection and check for unwanted new files. |
| <a id="unit-2a-4"></a>[2A.4 · Actions and contracts](#task-2a "Scope and verification · Actions and contracts") | Preserve View and System Actions, Invocations, state changes and the Flow’s input, direct outcomes, value formats and Handoff targets. | 3 | 2 | Flow model and source format | Reopen PASS with a hidden check and a direct expiry Failure. Exclude Cancellation, Crash and propagated Failures from direct declarations. Distinguish a Handoff from an Invocation. |
| <a id="unit-2a-5"></a>[2A.5 · Preserve expected paths](#task-2a "Scope and verification · Preserve expected paths") | Keep each Scenario’s original expectations and task membership independently of the current Flow, using [Action references](#unit-2a-4 "Identify the Actions behind visible steps"). | 3 | 2 | References and expected observations | Change the return to clear the form and reopen without a cache. The original expectation still says to keep the input. Only an explicit change of intent can update it. |

[2A.4 · Actions and contracts](#unit-2a-4 "Direct outcomes and allowed handoffs") · In the local build based on `0879efca`, [PASS](../guides/stellar-cli.md#flow-contract "Input, direct results and hidden verification step") declared expiry as its only direct failure. Reopening without a screen document or cache preserved four visits in order. Verification changed state in a System Action between the request and the return to sign-up. The receipt followed by handoff. The CLI and headless MCP agreed on the source and comparison. Declaring cancellation or a crash directly, using conflicting failure types, mixing interaction kinds or handing off outside the contract left the saved files unchanged.

[2A.5 · Preserve expected paths](#unit-2a-5 "Compare original expectations with the current route") · In a local build based on `0879efca`, we renamed the Flow, edited the cancellation handler and [compared the sign-up route](../guides/stellar-cli.md#flow-compare "Check the task and repeated visits") without a cache. The task and expectations survived. On the second visit to the form, clearing the alias flagged `retain` and disabling retry flagged `retry`. Expectations remained readable with the target missing. An explicit expectation edit restored a match. CLI and headless MCP comparisons agreed.

[Local verification · Version compatibility](../task-reports/V.10.15.md "Version compatibility · DEV-MAC") — Projects without Flows opened without adding one. Unsupported project and Flow versions were refused without rewriting their sources.

[Local verification · Stable references](../task-reports/V.10.14.md "Stable references · DEV-MAC") — Both callers resolved a moved and renamed definition. Breaking one target produced a diagnostic for that caller alone.

[Local verification · Screenless Flow](../task-reports/V.10.13.md "Screenless Flow · DEV-MAC") — Reopened two callers and one shared definition without a document or cache. The callers retained distinct return locations and undecided expiry text. A stale write was refused.

<a id="task-2b"></a>

### [2B · Edit only the intended return visit](../design/product-plan.md#task-2b "Resolve an edit to the owning branch")

Start from the [reopened Flow](#task-2a "Known caller and destination"). The [single-View preview](../../crates/prototype/src/presentation.rs "Fixed assignment for one presentation") supports [independent presentation state](../task-reports/XXX.4.3.md "Earlier preview evidence"). A placement alone cannot identify which call produced a visit. Use the same evaluator for saved calls, Handoffs, preview and queries.

- [ ] Use the [saved contract](#unit-2a-4 "Direct outcomes and Handoff targets") to follow an Invocation and a Handoff separately. An upload completes and hands off to a reader under the same parent. The reader’s Completion reaches only a forwarded Handler. Its Failure goes to the parent’s original call handlers and stops there if unhandled. The upload receives neither result. An unhandled Failure at ApplicationFlow ends the application.
- [ ] In [Journal](../design/flow.md#examples "Compare the results of saving a new or edited entry"), save a new entry and go back from the reader to the list. Then edit an existing entry and save. The existing reader stays open and shows the update. Trace the Handoff and the Invocation separately.
- [ ] In the nested fingerprint example, release the failing execution’s Actions and pass the same `LockedOut` code and value through the unhandled call to the first matching payment handler. Check the password fallback. Check Cancellation and Crash separately. Compare a repeat Completion while a screen remains active with a fresh attempt after expiry.
- [ ] Return to the same form through cancellation and expiry. For each visit, identify the definition, call site, branch and owning field. Follow only the selected route and record which branches were evaluated.
- [ ] Change the cancellation message on the second visit. Compare the initial visit, expiry and account recovery before and after undo, redo and reopening. Try an edit with both a shared and a local target. Leave the source unchanged until the scope is chosen.
- [ ] Combine [outcome routing](#unit-2b-1 "Who receives each outcome") and [visit resolution](#unit-2b-2 "Resolve a particular occurrence") to derive the visible sequence from the current Flow alone. Use only the selected paths to form a User Flow. Compare incremental and full results for the same selection. A hidden System Action can change what comes next without appearing in either view.

**Decision** · Record the selected visit and source diff. A change to any unintended path fails. Reuse the trace for [2D · Handoff](#task-2d "Explain a branch from saved sources") and [2E · Recovery](#task-2e "Recover the same branch and screen").

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-2b-1"></a>[2B.1 · Outcome routing](#task-2b "Scope and verification · Outcome routing") | Separate Completion from termination. Route Failures by Invocation or Handoff. | 2 | 2 | Outcome rules in the path evaluator | Complete twice in one execution. An unhandled Failure bubbles through a call and stops at the shared parent after a Handoff. |
| <a id="unit-2b-2"></a>[2B.2 · Visit resolution](#task-2b "Scope and verification · Visit resolution") | Resolve each visit to the Action, execution, call, branch, state and source field. Evaluate only the selected route. | 3 | 2 | Visit trace and source lookup | Return to one form through cancellation and expiry. Compare the two owning fields and the branches actually evaluated. |
| <a id="unit-2b-3"></a>[2B.3 · Scoped edits](#task-2b "Scope and verification · Scoped edits") | An ambiguous edit waits for the choice of shared or local scope. Undo and redo affect only the chosen target. | 3 | 2 | Edit commands and history | Edit the second visit’s cancellation message. Undo, redo and reopen. The first visit, expiry, recovery and saved expectations stay intact. |
| <a id="unit-2b-4"></a>[2B.4 · Resolve visible paths](#task-2b "Scope and verification · Resolve visible paths") | Resolve an ordered visible path across Flows and combine selected paths for one task without running a Scenario or a User Flow. | 3 | 2 | Path traversal and visit identity | Hide the biometric check, retain the fingerprint step and both visits to payment. Remove retry from PASS. The result must lose retry even if the expectation retains it. |

[2B.1 · Outcome routing](#unit-2b-1 "Failure boundaries for calls and handoffs") · In a local build based on `0879efca`, [route comparison](../guides/stellar-cli.md#flow-compare "Read intermediate completions and failures") showed the original and corrected addresses reaching the caller in one execution. A nested call relayed `LockedOut` and `keypad` to the payment passcode handler. After a handoff the same failure returned only to a matching handler on the original call. Otherwise it stopped at the shared parent. Only an explicitly forwarded handler received the successor completion. CLI and headless MCP both showed repeated completion and the failure boundary. Live application termination remains unverified.

[2B.2 · Visit resolution](#unit-2b-2 "Sources and state for repeated visits") · In a local build based on `0879efca`, we selected the [second visit to the sign-up form](../guides/stellar-cli.md#flow-compare "Compare cancellation and expiry notices"). Both routes returned to the same Action. Each recorded only its own handler and notice location. Expiry copy remained undecided. CLI and headless MCP agreed. The integrated build with state changes showed a pending request followed by a checked state after the hidden step. A retry at the same call site had a distinct execution number. Reselecting visits in the app remains unverified.

[2B.3 · Scoped edits](#unit-2b-3 "Shared definitions and individual handlers") · In a local build based on `0879efca`, a [visit edit](../guides/stellar-cli.md#flow-edit-visit "Choose a scope and undo the change") changed one line of sign-up cancellation copy. The initial visit, expiry, recovery and expectations stayed intact. After reopening, undo and redo restored all three files byte for byte. Renaming the shared verification Action affected both callers. Missing and invalid scopes, a different visit’s revision and undo after a shared definition change were refused. App edit history remains unverified.

[2B.4 · Resolve visible paths](#unit-2b-4 "Shared steps and selected branches") · In a local build based on `0879efca`, we [overlaid sign-up cancellation and expiry](../guides/stellar-cli.md#flow-overlay "Follow visible visits and branches") and added success. Removing and reordering selections, renaming shared verification and restoring it produced the same results in headless MCP and a fresh CLI projection. The integrated build kept payment → fingerprint → payment while excluding hidden biometrics. Removing retry left it only in the expectation. Mixed tasks and duplicate selections were refused. App display remains unverified.

<a id="task-2c"></a>

### [2C · Match what people see, select and inspect](../design/product-plan.md#task-2c "Resolve final screen values consistently")

Use the [reviewed changes](#task-1b "Boundaries between edit and render paths"), [mixed component](#task-1c "One design across readers") and [measurement conditions](#task-1d "Comparable inputs and cache state"). [Variant precedence](../task-reports/IX.7.6.md "Which override wins") does not guarantee that the [scene converter](../../crates/scene/src/document.rs "Visibility handling and unapplied patches") applies every patch.

- [ ] Change a token, binding, nested instance override and slot order separately. Switch Variant. Record which definition or override determined each value and which uses changed.
- [ ] Compare text, bounds, spacing, visibility and child order across full and incremental layout, drawing, hit testing, preview, queries and supported exports. Run engine hit tests at the same coordinates before and after hiding an item. The hidden item must drop out of the results. Repeat with actual clicks during [basic editing](editor.md#task-3a "Compare native canvas clicks with engine hit tests"). Locate each unsupported patch in the source.

**Decision** · Keep the value and origin comparison for [2D · Handoff](#task-2d "Show the reason for a value"). A stale hit target, silent omission or unexplained difference blocks acceptance. Identify any unavailable consumer explicitly.

Remeasure the slow stages from [prior runs](../design/product-plan.md#stage-5 "Large container edits, Variant switching and Pan") under matching conditions and compare them with the [stage limits](../../config/performance-budgets.yaml "Budgets for individual interaction stages"). Correctness is a prerequisite for all timings. Check [app performance](acceptance.md#performance "Measure the full input path on reference hardware") separately.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-2c-1"></a>[2C.1 · Value origins](#task-2c "Scope and verification · Value origins") | Resolve each property to its final value and the token, binding, definition or override that set it. Locate unsupported changes. | 3 | 2 | Property resolution and source diagnostics | Change a nested override and switch Variant. Check which source applies, then trace an unsupported change to its location. |
| <a id="unit-2c-2"></a>[2C.2 · Incremental layout](#task-2c "Scope and verification · Incremental layout") | Full and incremental layout agree on text, bounds, spacing, visibility and child order for every affected use. | 3 | 2 | Dependency tracking and layout | Reorder slots and change a bound value. Rebuild from scratch and compare every affected use with the incremental result. |
| <a id="unit-2c-3"></a>[2C.3 · Drawing and selection](#task-2c "Scope and verification · Drawing and selection") | The engine draws and selects elements at their current bounds and excludes hidden elements. | 3 | 2 | Scene updates and hit testing | Move and hide an element. Check the old and new coordinates against the drawn result after each change. |
| <a id="unit-2c-4"></a>[2C.4 · Preview and inspection](#task-2c "Scope and verification · Preview and inspection") | Preview, queries and supported exports reflect the same resolved screen. Each unsupported operation is identified. | 3 | 2 | Consumers of resolved properties | Switch Variant and compare text, spacing and order in each output. Record unavailable paths and reject silent omissions. |
| <a id="unit-2c-5"></a>[2C.5 · Large container edits](#task-2c "Scope and verification · Large container edits") | A single property edit keeps scene updates within the stage limit while correctly updating child positions. | 3 | 2 | Scene reconstruction and spatial index | Move the largest container and undo. Compare child positions against a full rebuild and time scene updates separately. |
| <a id="unit-2c-6"></a>[2C.6 · Variant switching](#task-2c "Scope and verification · Variant switching") | Switching Variant limits reevaluation to affected uses. Binding, layout and scene updates each stay within their budget. | 3 | 2 | Dependencies and incremental layout | Switch back and forth with a warm cache. Compare each result to a full evaluation and record timings by stage. |
| <a id="unit-2c-7"></a>[2C.7 · Pan render graph](#task-2c "Scope and verification · Pan render graph") | Pan keeps render graph work and command encoding within their combined limit without dropping newly visible elements. | 3 | 2 | Visible candidates and graph updates | Pan across a viewport boundary and back. Compare visible IDs to a full rebuild and isolate graph cost from total Pan time. |

**Local integration evidence** · Measurements from a working copy based on [0879efca](https://github.com/taeyoon0137/project-stellar/commit/0879efca6911ae82c4b93789e0b4e3f068e6612f "Base for the local checks") · Apple M3 Max · macOS 27.2.1 · Release replay with a warm cache at 1920×1080. CLI and MCP checks used debug builds. Reference hardware and the regular editor input path remain unverified.

- [2C.1 · Value origins](#unit-2c-1 "Local integration evidence") · A saved component returned 79 rows across 40 MCP pages. A source change invalidated the previous cursor. Check the [CLI and MCP arguments](../guides/stellar-cli.md#query-source-span "Read the source of each value") before comparing revisions.
- [2C.2 · Incremental layout](#unit-2c-2 "Local integration evidence") · Changing the order of two Slot children also changed the first child’s height from 36 to 44 px. The integrated preview, HTML and SwiftUI agreed on order and height. The text replay compared 1,000 transitions with full layout.
- [2C.3 · Drawing and selection](#unit-2c-3 "Local integration evidence") · The move and hide replay matched full computation for 11 frames and 85 ordered hit stacks. This checks engine selection. AppKit pointer handling remains open.
- [2C.4 · Preview and inspection](#unit-2c-4 "Local integration evidence") · CLI and MCP PNG output agreed for one and two lines of Korean text. SVG used outlines. HTML preserved ancestor visibility for a selected Frame and rejected Text. SwiftUI rejected a hidden root. See [Variant examples](../guides/stellar-cli.md#preview-variant "Inspect and export the same state").
- [2C.5 · Large container edits](#unit-2c-5 "Local integration evidence") · In the 200,000-node document, 2,000 on-screen move and undo frames matched full computation. Scene update p99 was 0.044 ms in the core replay. Continuous entry into view cost 1.739 ms p99 for graph and encoding in a later offscreen run and needs further work.
- [2C.6 · Variant switching](#unit-2c-6 "Local integration evidence") · The text replay affected 464 of 4,062 binding targets. Binding, layout and scene update p99 were 0.233, 0.325 and 0.284 ms. Full calculation agreed on all 1,000 frames and 7,000 ordered hit stacks.
- [2C.7 · Pan render graph](#unit-2c-7 "Local integration evidence") · Pan and zoom each matched the full calculation on 1,002 frames. For pan over 200,000 nodes the offscreen graph and encoding p99 was 0.397 ms. The integrated AppKit pan run with the 20,000-node fixture took 4.661 ms for that stage, above 1.25 ms. Neither run establishes performance on the reference Mac.

After reusing draw storage and clip indices, three alternating warm runs per version on the 20,000-node fixture reduced the median offscreen zoom graph p99 from 0.524 to 0.329 ms. Including command preparation, it fell from 1.577 to 1.423 ms, still above 1.25 ms. Metal pixel hashes matched on all 2,004 pan and zoom frames, including after the subsequent color conversion changes.

Before the next optimization, 2,320 continuous movement frames and 16,240 hit stacks matched full computation. We then reused effect records for transparent draws and normal blending and repacked large vertex buffers less often. Across four interleaved runs per version, vertex transfers fell from 265,139,428 to 156,608,148 bytes per replay. Peak draw calls per frame rose from 359 to 618. Median graph and command preparation p99 fell from 2.581 to 2.264 ms, above the 1.25 ms limit. Median GPU p99 was 4.854 ms, above 4.0 ms. After the change, all 2,320 frames and 16,240 hit stacks again matched full computation. The Metal pixel hashes also matched the reference on every frame.

<a id="task-2d"></a>

### [2D · Explain a design from the saved project](../design/product-plan.md#task-2d "Trace uses and decisions without the editing session")

Begin with [reader discrepancies](#task-1c "Reproduce the first mismatch"). Reuse [revision-aware queries](../task-reports/XXIV.4.3.md "Project and component query coverage") and [source locations](../task-reports/V.10.10.md "Existing lookup from node to file and lines"). The [headless MCP reader](../../crates/mcp-core/src/headless/components.rs "Component resource paging and queries") reads saved data.

- [x] Change one public property, reopen and repeat all three reads. Match IDs, values, definitions, uses and diagnostic locations. Check that unrelated files retain their hashes.
- [ ] In a fresh working tree, answer the opening question for both callers from source alone. The source itself can serve as the handoff. If a separate JSON or YAML handoff is provided, check that it yields the same answers on its own. Compare against the [stored calls](#task-2a "Stable references"), [visit trace](#task-2b "Branch that owns the return") and [resolved values](#task-2c "Why each value applies").
- [ ] Retrieve the [original expectation](#unit-2a-5 "Recorded before extraction") and the [current visible path](#unit-2b-4 "Derived from the saved Flow") separately by task, Scenario and visit. When the form now clears on cancellation, identify the first difference and cite the Action, call and handler responsible. Check agreement across the reader, CLI and headless MCP.

**Decision** · Record each answer with the caller, destination, retained input, referenced package version if any, open decisions and supporting references. Missing evidence must remain visible. A guessed answer or reliance on prior chat or cache blocks [editor review](editor.md#task-3b "Navigate the same design across editing modes").

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-2d-1"></a>[2D.1 · Component details](#task-2d "Scope and verification · Component details") | The project reader, CLI and headless MCP return all supported children in order, with matching IDs, parents, kinds and values. | 5 | 2 | Comparison across tool processes | Fetch every page of two same-name components by ID. Each result must include its own Text, Image and nested instance. |
| <a id="unit-2d-2"></a>[2D.2 · Definitions and uses](#task-2d "Scope and verification · Definitions and uses") | A public property edit preserves the link between its definition, uses and diagnostics at the saved revision. | 3 | 2 | Property edits and reference index | Reopen after an edit. Follow the ID both ways, check the saved value and compare unrelated file hashes. |
| <a id="unit-2d-3"></a>[2D.3 · Source handoff](#task-2d "Scope and verification · Source handoff") | Saved definitions show each caller’s return, retained input, cited sources, unresolved choices and any referenced package version. | 3 | 2 | Call traces and source references | Explain both cancellations in a fresh checkout. Cite expected and actual results separately. Leave gaps open. Compare a separate handoff if available. |

[2D.1 · Component details](#unit-2d-1 "Child order and values") · The [reader comparison](#task-1c "Saved source, CLI and MCP by revision") covered 73 pages across eight revisions. In the last revision we read two definitions named Card by ID and checked each one’s Text, Image and nested instance.

[2D.2 · Definitions and uses](#unit-2d-2 "Compare uses and source locations") · With local changes based on `0879efca`, we changed the default of Badge’s public `enabled` property from `true` to `false` and reopened the project. Only the interface file changed. The CLI and headless MCP linked the declaration on line 6 to the nested instance on line 71 of Card by ID and kept its explicit `true` override. Making the property private produced `private-property` at line 71 in both queries. Source validation, edit validation and HTML export rejected the invalid project. The existing session also rejected the old page cursor.

<a id="task-2e"></a>

### [2E · Recover one edit across files](../design/product-plan.md#task-2e "Protect design consistency through interruptions")

Start with the [stored project](#task-2a "Project with stable references") and check the [same visit](#task-2b "Branch and screen to recover"). The [save journal](../task-reports/V.10.5.md "Existing recovery work and limitations") covers multi-file saves. The [semantic snapshot](../../crates/semantic-diff/src/snapshot.rs "Object kinds represented in a change") has no dedicated Flow or call kind.

- [ ] Change a return path and the linked screen message together. Keep before and after hashes. On separate disposable copies, interrupt the save between writes, simulate a disk error and remove only the derived cache.
- [ ] Reopen each copy and inspect both files, resolved references and the restored visit. Repeat with an external edit since opening. Record which unsaved changes can be recovered and which require a decision.
- [ ] Repeat with one edit that moves draft Actions into a shared Flow and redirects both callers. Include any changed references to a named path. Reopen each copy. Every Action must have exactly one owner, every reference must resolve at that revision and the original expectations must still be readable.

**Decision** · Retain the interruption point, recovered revision and diagnostics. Accept only a coherent prior or new state. A mixed revision, overwritten external edit or silent loss of unsaved work blocks [basic editing](editor.md#task-3a "Open, edit, undo and save a project").

Repeat the [large document measurement](../design/product-plan.md#stage-5 "Baseline for initial and subsequent saves") under matching conditions. Apply [source I/O limits](../../config/performance-budgets.yaml "First and edited save limits by document size") only to the sizes they cover.

| PR unit | Acceptance condition | [W](weights.md#scale "Workload scale") | [D](weights.md#scale "Difficulty scale") | Estimate basis | Verification |
| --- | --- | --- | --- | --- | --- |
| <a id="unit-2e-1"></a>[2E.1 · Consistent recovery](#task-2e "Scope and verification · Consistent recovery") | Recover each edit at a single revision, including references and the visit. Check both a Flow with its linked screen and a shared Flow with both callers. | 5 | 3 | File system failures and process interruption | Interrupt between writes, simulate a disk error and remove the cache separately. Reopen and match all hashes to the same revision. |
| <a id="unit-2e-2"></a>[2E.2 · External edits during recovery](#task-2e "Scope and verification · External edits during recovery") | Preserve external saves and identify unsaved work that can be restored or needs a decision before writing. | 5 | 3 | Concurrent writes and recovery across processes | Save externally after opening, then interrupt the local save. Reopen and check the external edit and the reported status of local work. |
| <a id="unit-2e-3"></a>[2E.3 · Save latency](#task-2e "Scope and verification · Save latency") | Reduce first-save time on the large document, meet first and repeated save budgets where defined and keep editing independent of disk writes. | 5 | 3 | Background encoding, disk writes and concurrent editing | At each budgeted size, compare the single first save and the median of repeated saves after edits against their respective limits. Repeat on the large document and verify the saved revision after another edit. |
