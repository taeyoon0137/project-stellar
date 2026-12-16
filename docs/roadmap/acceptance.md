# Stellar review and release criteria

**English** · [한국어](acceptance.ko.md "Stellar 검토와 출시 기준 한국어판") · [Roadmap](README.md#scope "User tasks and their prerequisites")

**Work is at the preparation stage for the engine review.** All checks below remain open. The [baseline review](README.md#baseline "Separate merged work from local branches") covers source and records. Execution evidence is still needed.

| Decision | Question | Where to investigate a failure |
| --- | --- | --- |
| [Engine review](#engine "Reach the same conclusion from the same source") | Can someone explain a call and its outcome with the app closed? | [Specification and engine](engine.md "Source, interpretation, editing and recovery") |
| [First hands-on review](#first-use "A designer completes the task independently") | Can a designer build sign-up without assistance and change only the cancellation path? | [Editor](editor.md#task-3a "From basic edits to external changes") |
| [Initial release](#release "Product criteria and technical requirements for a release candidate") | Can a team open the project on a new machine, work with agents inside and outside the app and recover from failure? | [Collaboration](editor.md#task-4c "Merges and external saves") · [Release evidence](../release/initial-release-checklist.md "Links between technical criteria and evidence") |
| [Product acceptance](#product "Review design, reuse and collaboration together") | Can someone else and an agent take over the same design and change the intended experience? | [Packages](editor.md#task-4b "Public definitions and locked versions") · [Agents](editor.md#task-4d "Evidence, approvals, changes and undo") |

<a id="example"></a>

## Compare the same example

Sign-up and account recovery call one shared PASS identity verification Flow. The outcomes below are design choices for this example. They make no assumptions about the service’s actual rules. Use fictitious input only.

| Path | Expected result | Also check |
| --- | --- | --- |
| Sign-up → verification succeeds | Proceed to the next sign-up step. | No cancellation or expiry message appears. |
| Sign-up → verification cancelled | Return to sign-up with entries intact and show a cancellation message. | The first visit has no cancellation message. |
| Sign-up → verification expires → retry | Offer another attempt and follow its outcome. | The path can be saved even if the expiry copy is undecided. |
| Account recovery → verification cancelled | Return to account lookup. | No sign-up copy or entries carry over. |

<a id="engine"></a>

## Engine review

- [ ] Compare the [expected paths](engine.md#task-1a "Write outcomes and counterexamples first") with results from an empty cache. Explain the caller, outcome, return point, retained input and open questions from the source. If a separate handoff exists, it must yield the same answers and cite the same definitions.
- [ ] Change only the cancellation message. Save, rename and reopen. Other calls and the shared definition must remain intact. Distinguish older formats, undecided values, broken references and unsupported versions.
- [ ] Reproduce [an interrupted multi-file save](engine.md#task-2e "Recover one consistent edit") and cache removal separately. Compare full and incremental evaluation. Data loss, mixed revisions or missing results block the affected path.

<a id="first-use"></a>

## First hands-on review

- [ ] A designer starts in an empty Git project, defines the Flow and connects a sign-up screen and input component. Record where developer assistance, a terminal or a completed sample becomes necessary. The review stays open if the designer depends on that help.
- [ ] Find the same cancellation point in [all three modes](editor.md#task-3b "Preserve the call and visit through an edit"). Change the message in Scenario, inspect its impact in User Flow, then undo it in Flow. Switching modes alone must leave the files unchanged. Redo, save, quit and reopen the app. Compare all four paths above.
- [ ] Edit and save that message in another tool. Locate the visible change without manually refreshing or losing the selection and zoom. Check Korean text composition, keyboard navigation, reading order and preview behavior.

At this point a designer can evaluate the product directly. This review can proceed without separate packages or a connected agent. The collaboration checks below must also pass before launch.

<a id="release"></a>

## Initial release requirements

**The first macOS release includes the in-app agent, external MCP access and task skills.** Assess these journeys alongside the [technical criteria](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#41-initial-release-acceptance-criteria "Platform, document, performance and Git requirements"). Reconcile the [existing build conditions](#release-gap "Why the previous exclusion checks must change") and obtain separate approval before shipping.

- [ ] Restore the locked versions of component and token libraries, imported images and SVGs in a fresh working tree. Distinguish read-only definitions from overrides at their uses. Reopen without a cache and compare the result.
- [ ] In [Git collaboration](editor.md#task-4c "Merge independent changes and resolve conflicts on one property"), review and merge cancellation and expiry separately. Protect the design through conflicts, damaged files, rapid external saves and interrupted writes. A person or tool must be able to read and edit the source outside the app.
- [ ] Check [performance](#performance "Measure the app and record I/O separately") alongside [existing release gates](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#15-단계-완료-게이트 "Performance, security, recovery and packaging criteria"). The [technical checklist](../release/initial-release-checklist.md#요약 "Coverage of evidence links") records links. Verify actual outcomes independently. Apply the [Windows deferral](../adr/ADR-0006-windows-support-deferred.md#decision "Scope of macOS verification and deferred conditions").
- [ ] Verify [agent connections and skills](#policy "Run the same task in the app and through an external MCP client"). Check [tool and guidance updates](#feature-updates "Compare instructions against actual capabilities") across all features included in the release.

<a id="policy"></a>

### Use the same design operations inside and outside Stellar

**The initial release requires the in-app agent, external MCP access and task skills for both.** Connecting an agent is optional for each user. Editing and external file updates must work without a connection. The approach follows [Arch’s shared tool catalog](https://github.com/taeyoon0137/arch-browser/blob/e02b0a4ae27f655bb2a77d45a352444440973730/docs/agents.md#catalog "Operation definitions for in-app and external tools") and [skills and topic guides](https://github.com/taeyoon0137/arch-browser/blob/e02b0a4ae27f655bb2a77d45a352444440973730/docs/agents.md#harness-and-skills "How Arch passes guidance to sessions and outside clients").

| Entry point | Initial release experience | Authority |
| --- | --- | --- |
| In-app agent | Ask a question about the selected visit, inspect evidence and affected paths, then approve or reject an edit. Review and undo applied changes. | Start with [a CLI the user installed and signed into](../adr/ADR-0005-agent-tool-layers.md#4-l3-내장-에이전트 "Who starts the session and enforces permissions"). The app manages session and selection scope. |
| External MCP client connected to the app | Confirm the project to connect. Given the same revision, target and permissions, the operation produces the same evidence and changes as the in-app route. | Grant and revoke each external connection separately. It inherits no approvals from an in-app session or another project. |
| MCP without the app | Read and validate the saved state of a designated trusted project. Explain that live selection and unsaved edits are unavailable. | [Headless access](../guides/stellar-cli.md#read-a-trusted-project-through-mcp "Current read-only path for saved data") is read-only. Never reroute a denied write. |
| Task skills | Sessions use topic guides for the current task. A short entry skill (`SKILL.md`) points outside clients to available MCP tools and guidance for the installed version. | Skills describe procedures. Check connection, read, proposal and apply permissions at call time. Installing a skill grants no privileges. |

- [ ] Repeat the [sign-up cancellation edit](editor.md#task-4d "Evidence, proposals, rejection and undo for one visit") in the app and over external MCP on separate copies of the same source. Compare caller, visit, affected paths and saved diff. Rejection or revocation must prevent further writes.
- [ ] Following [Arch’s external skill installation pattern](https://github.com/taeyoon0137/arch-browser/blob/e02b0a4ae27f655bb2a77d45a352444440973730/docs/agents.md#skills-for-outside-agents "Target selection and protection of edited copies"), show the location and version before installing, updating or removing a skill. At the user’s chosen destination, replace or remove only unmodified copies installed by Stellar. Preserve existing user skills and local edits.

Review direct file writes under [external updates](editor.md#task-3d "Distinguish file changes from connected sessions"). Direct API key connections require a separate decision about credential storage, transmission destinations and consent.

<a id="feature-updates"></a>

### Keep tools and skills current with each feature

Review the following in the **same PR** that adds, changes or removes a feature. The app and MCP discover permitted operations from common definitions. Skills refer to the current tools and topic guides. Start with the [existing tool definitions](../../crates/agent-protocol/src/catalog/tools.rs "Tool names, input schemas and permissions").

- [ ] **Availability.** Record what the in-app session, attached external MCP client and headless MCP client can each do. For a human-only interaction, explain why and identify the outcome an agent can inspect.
- [ ] **Calls and guidance.** Update affected tool and resource inputs, results, errors, permissions, CLI help, session guidance, external skills and English and Korean examples together. Allow clients to refresh the list after a permission or version change. If an old skill requests a removed operation, explain supported alternatives or how to update.
- [ ] **Verification.** Compare allowed, denied and revoked calls and resulting changes on the same example. Stale references to unavailable operations, writes beyond approval or overwritten user skills keep the change open. Record the results or why there is no impact in the [PR template](../../.github/pull_request_template.md "Where to record affected routes and verification").

For example, when adding “Find uses” to shared components, the app and external tools must report the same uses for the same definition ID and revision. A saved-state reader must identify its inability to see unsaved edits. Teach the skill to inspect uses first and ask whether the intended target is the shared definition or one override.

<a id="release-gap"></a>

### Release blockers in the existing build

The [current initial build configuration](../release/initial-release-features.yaml "Earlier requirement to disable MCP and agent features") and [validator](../../tools/xtask/src/release_inventory.rs "The existing check only accepts disabled features") still reject both features when exposed. **Passing the existing checks is insufficient for the new release.**

- [ ] Follow the [release transition plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#agent-release "Align build settings, permissions, dependencies and release evidence") to verify the panel, MCP connection and skills in the candidate app. Detect missing required features as well as unintended exposure. Link results to the [release evidence](../release/acceptance-evidence.yaml "Evidence for technical acceptance criteria").

<a id="product"></a>

## Product acceptance

- [ ] Repeat the initial release journeys on the same candidate revision. Connect a shared verification project and a design system as separate packages. Trace their Flows, screens, components, tokens and assets. Inspect the impact of a version change and verify the results of returning to the previous version.
- [ ] Compare [values, assets, tokens and media](editor.md#task-4a "Behavior to preserve during reuse, replacement and playback"). Distinguish whole-image actions from interactions inside an SVG. Identify any interactions that will be lost before replacing the source. Check an audio-only path too.
- [ ] In a fresh working tree, an agent locates the basis for cancellation without prior chat history. Reject or interrupt a proposal and confirm that no unauthorized writes occur. Apply only approved changes and undo them. The person’s independent edits must survive.
- [ ] Reopen the project after the person and the agent have each made edits. Compare it with the [shared example](#example "Expected results for each caller"). Repeat the performance review with packages, editing and collaboration active. Leave acceptance open for any unverified required path.

<a id="performance"></a>

## App performance and evidence

Use the [reference hardware and document sizes](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#52-reference-hardware-for-performance "M1 with 16 GB and the document size limits"), [performance contract](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#6-interaction-performance-contract "Stage budgets from input receipt through GPU submission and presentation scheduling") and [measurement configuration](../../config/performance-budgets.yaml "Sample counts, thread occupancy and I/O budgets") together.

- [ ] On an Apple M1 with 16 GB, include 200,000 active nodes and 20,000 visible nodes. Separate cold and warm caches. Compare timing only when full and incremental evaluation agree. Collect at least 1,000 samples per required performance scenario.
- [ ] Measure from app input receipt to GPU submission and presentation scheduling. The p50, p95 and p99 limits are 5, 7 and 9 ms respectively. The controllable maximum is 10 ms. Hover, selection and handles have an 8 ms ceiling. Limit GPU execution p99 to 4 ms, single UI or document thread occupancy to 2 ms and the presentation queue to one frame. Check each stage ceiling as well.
- [ ] Record large container edits, Variant changes, Pan, text and token edits, and mode switches separately. Repeat these interactions while the agent streams a response to check [streaming load](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxix6-e2e불변식 "Canvas responsiveness and memory limits while the agent streams output"). Track opening, first save, repeat saves, Git merges and time from an external save to its visible result separately from input latency. Missing the latest valid change is a failure.

Separate [historical measurements](../design/product-plan.md#stage-5 "Limits of earlier developer hardware and core replay") from actual app results. For each decision, record the commit, environment, example version, observations, failing path and evidence link. Update the [resume point](README.md#resume "Task evidence and handoff").
