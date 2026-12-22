# Review of 57 implementation drafts

**English** · [한국어](draft-review.ko.md "기존 초안별 유지 및 재작업 근거") · [Roadmap](README.md#first "Design sequence and prerequisites") · [Launch additions](weights.md#revision "Seven new reviewable outcomes") · [Credit](coverage.md#features "Verified and merged work")

<a id="summary"></a>

## Decision criteria

**Keep 24 drafts and rework 33.** This review maps the recorded scope and limits of each local draft based on [develop · b5f375cd](https://github.com/taeyoon0137/project-stellar/commit/b5f375cd8464449a88f0bafe63105d75c0d3ee3f "Development baseline for the 57 drafts") to the [revised design process](../design/flow.md#design-process "Discover shared Flows from concrete paths and compare with original intent"). Unit links lead to public acceptance criteria. The drafts and patches remain unmerged.

- **Keep** the listed implementation as a candidate for direct reuse. The last column gives the check after integration.
- **Rework** applies where the draft lacks or misinterprets a required behavior. Preserve the third column and address the last column.
- Earlier integration evidence covers compilation of 168 product files assembled in a separate copy. This review did not run the app. Neither decision grants acceptance, approval to merge or product credit. Compare dependent drafts against their immediate parent to avoid carrying shared changes twice.

The 33 rework decisions have different causes. [2B.2 · Visit resolution](engine.md#unit-2b-2 "Acceptance and verification for Visit resolution") needs to follow failures through intermediate Flows under the revised criteria. [4C.4 · Commit and push](editor.md#unit-4c-4 "Acceptance and verification for Commit and push") still lacks remote delivery from the original scope. In both cases, preserve existing behavior and review the missing part separately.

| Area | Keep | Rework | Total |
| --- | ---: | ---: | ---: |
| [Shared engine](#engine "Shared engine draft decisions") | 9 | 10 | 19 |
| [Editor](#editor "Editor draft decisions") | 8 | 9 | 17 |
| [Reuse and collaboration](#collaboration "Reuse and collaboration draft decisions") | 7 | 14 | 21 |
| **Total** | **24** | **33** | **57** |

[Outside the drafts](#remaining "Three launch gaps, seven later units and the new launch units")

<a id="engine"></a>

## Shared engine

| Unit and criteria | Decision | Reusable work | Verification or required change |
| --- | --- | --- | --- |
| [2A.1 · Screenless Flow](engine.md#unit-2a-1 "Acceptance and verification for Screenless Flow") | Rework | Screenless calls, branch notices and retained input | Location names cannot identify Actions. Bind stable references. |
| [2A.2 · Stable references](engine.md#unit-2a-2 "Acceptance and verification for Stable references") | Keep | Stable IDs across renames and diagnostics per call | Check Action references during concurrent moves and diagnose only broken links. |
| [2A.3 · Version compatibility](engine.md#unit-2a-3 "Acceptance and verification for Version compatibility") | Keep | Reject unsupported versions and fields and preserve the source | Reopen earlier files and check that an unknown contract prevents overwrites. |
| [2B.1 · Outcome routing](engine.md#unit-2b-1 "Acceptance and verification for Outcome routing") | Rework | Per-call dispatch and repeated completion in the prototype | Connect saved Invocations, Handoffs and preview to one evaluator. |
| [2B.2 · Visit resolution](engine.md#unit-2b-2 "Acceptance and verification for Visit resolution") | Rework | Repeated visits to one location and cancellation handling | Follow propagated failures through intermediate Flows to their handler. Direct declarations miss these paths. |
| [2B.3 · Scoped edits](engine.md#unit-2b-3 "Acceptance and verification for Scoped edits") | Rework | Undoable CLI edit of one caller’s notice | Resolve shared versus single-visit scope after extraction and replay the chosen edit. |
| [2C.1 · Value origins](engine.md#unit-2c-1 "Acceptance and verification for Value origins") | Keep | Variant value origins and overrides | Compare displayed and source values through nested instances. |
| [2C.2 · Incremental layout](engine.md#unit-2c-2 "Acceptance and verification for Incremental layout") | Rework | Binding invalidation and slot text and visibility | Connect automatic slot layout and displayed computed values, then compare with a full layout. |
| [2C.3 · Drawing and selection](engine.md#unit-2c-3 "Acceptance and verification for Drawing and selection") | Rework | Exclude hidden items and recheck pending selections | Carry the initial click position so a move before dispatch can be resolved against current geometry. |
| [2C.4 · Preview and inspection](engine.md#unit-2c-4 "Acceptance and verification for Preview and inspection") | Rework | CLI visibility and PNG/SVG output | Expose consistent slot order, text and structure to the app and MCP. |
| [2C.5 · Large container edits](engine.md#unit-2c-5 "Acceptance and verification for Large container edits") | Keep | Reuse work for local edits in large containers | Compare bounds and content with full recomputation and measure latency. |
| [2C.6 · Variant switching](engine.md#unit-2c-6 "Acceptance and verification for Variant switching") | Keep | Reuse sibling layout on visibility-only changes in absolute layout | Compare other cases with a full layout and time binding, layout and scene updates. |
| [2C.7 · Pan render graph](engine.md#unit-2c-7 "Acceptance and verification for Pan render graph") | Keep | Reuse the visible list and render graph order while panning | Check items crossing viewport edges and frame times. |
| [2D.1 · Component details](engine.md#unit-2d-1 "Acceptance and verification for Component details") | Keep | Distinguish namesakes and preserve mixed child order | Compare CLI and MCP IDs and ordering across catalog pages. |
| [2D.2 · Definitions and uses](engine.md#unit-2d-2 "Acceptance and verification for Definitions and uses") | Keep | Public properties, direct uses and override diagnostics | Cross-check overrides in other documents and uses after reopen. |
| [2D.3 · Source handoff](engine.md#unit-2d-3 "Acceptance and verification for Source handoff") | Rework | JSON handoff of returns, retained input and open decisions | Distinguish original expectations from observed paths and cite Actions, visits and failure handlers. |
| [2E.1 · Consistent recovery](engine.md#unit-2e-1 "Acceptance and verification for Consistent recovery") | Rework | A save journal for the first document and selected Flows | Wire extraction into the app and recover references and expectations at one revision. |
| [2E.2 · External edits during recovery](engine.md#unit-2e-2 "Acceptance and verification for External edits during recovery") | Rework | Recheck target and parent before recovery | An external write can still follow the check. Preserve both the external save and pending work. |
| [2E.3 · Save latency](engine.md#unit-2e-3 "Acceptance and verification for Save latency") | Keep | Reduce list building and copying during save | Compare bytes and latency under identical conditions before and after extraction. |

<a id="editor"></a>

## Editor

| Unit and criteria | Decision | Reusable work | Verification or required change |
| --- | --- | --- | --- |
| [3A.1 · Project creation](editor.md#unit-3a-1 "Acceptance and verification for Project creation") | Keep | New and Open in the File menu | Check creation, cancellation, reopening and entry into the editor in a real window. |
| [3A.2 · Screen composition](editor.md#unit-3a-2 "Acceptance and verification for Screen composition") | Rework | Edit screens inside a Flow and move between steps on a Feature page | Bind screens to Actions and visits independently of step names. Preserve the editing position on save failure. |
| [3A.3 · Selection and geometry](editor.md#unit-3a-3 "Acceptance and verification for Selection and geometry") | Keep | Move, hide and resize free-layout instances by axis | Compare auto-sized text and hit regions across a save. |
| [3A.4 · Layout and style](editor.md#unit-3a-4 "Acceptance and verification for Layout and style") | Keep | Layout, spacing, paint and corners with linked properties protected | Check linked and literal values separately after reopening. |
| [3A.5 · Text and focus](editor.md#unit-3a-5 "Acceptance and verification for Text and focus") | Keep | Range edits and recovery of failed text drafts | Check saving and cancelling during Korean composition, mixed styling and focus changes. |
| [3A.6 · Instance overrides](editor.md#unit-3a-6 "Acceptance and verification for Instance overrides") | Keep | Override and reset an instance background on new components | Check older definitions and unaffected instances after undo and reopen. |
| [3A.7 · Save recovery](editor.md#unit-3a-7 "Acceptance and verification for Save recovery") | Rework | Recover, postpone or discard a pending screen | Cover never-saved documents and pending Flows. Restore screens and links together after interrupted extraction. |
| [3A.8 · Canvas responsiveness](editor.md#unit-3a-8 "Acceptance and verification for Canvas responsiveness") | Keep | Coalesce events and wait for precise results at interaction boundaries | Measure input and GPU time and check final position on large documents. |
| [3B.1 · Flow before screens](editor.md#unit-3b-1 "Acceptance and verification for Flow before screens") | Keep | Group Flows by Feature and author directly without screens | Keep this entry point for known boundaries. Reopen cancellation and expiry paths. |
| [3B.2 · Visit across modes](editor.md#unit-3b-2 "Acceptance and verification for Visit across modes") | Rework | Share calls, outcomes and visit order within one caller | Resolve the same Action occurrence across callers and after extraction. |
| [3B.3 · Edit across modes](editor.md#unit-3b-3 "Acceptance and verification for Edit across modes") | Rework | Scoped notice editing and impact display | An intervening draft edit clears history. Retain undo across edits and modes. |
| [3B.4 · Find a call](editor.md#unit-3b-4 "Acceptance and verification for Find a call") | Rework | Navigate to calls and broken links | Resolve propagated failures before diagnosing dangling links and navigate to the actual handler. |
| [3C.1 · Outcome preview](editor.md#unit-3c-1 "Acceptance and verification for Outcome preview") | Rework | Compare returns and retries from the same input | Replay visible steps through connected screens, nested calls and Handoffs. |
| [3C.2 · Accessible choices](editor.md#unit-3c-2 "Acceptance and verification for Accessible choices") | Rework | Keyboard, reading order and narrow layouts for result controls | Extend review to focus return and next choices on the designed screens and sheets. |
| [3C.3 · Preview isolation](editor.md#unit-3c-3 "Acceptance and verification for Preview isolation") | Keep | Isolate preview inputs and late responses | Reopen and check that runtime state cannot change sources or saved expectations. |
| [3D.1 · Visible external save](editor.md#unit-3d-1 "Acceptance and verification for Visible external save") | Rework | Reload external saves and highlight changed notices | Include changed Actions and links, preserving selection and the last valid state. |
| [3D.2 · Continue editing](editor.md#unit-3d-2 "Acceptance and verification for Continue editing") | Rework | Keep independent notice edits and pause saves on conflict | Resolve visits after structural changes and ask for a choice on ambiguity. |

<a id="collaboration"></a>

## Reuse and collaboration

| Unit and criteria | Decision | Reusable work | Verification or required change |
| --- | --- | --- | --- |
| [4A.1 · Direct fills](editor.md#unit-4a-1 "Acceptance and verification for Direct fills") | Keep | Batch edits to matching literal fills in a selection | Check equal-valued tokens and subsequent independent edits. |
| [4A.2 · Token references](editor.md#unit-4a-2 "Acceptance and verification for Token references") | Rework | Resolve saved background and fill tokens | Enable authoring references and updating only bound uses. |
| [4A.3 · Imported assets](editor.md#unit-4a-3 "Acceptance and verification for Imported assets") | Rework | Reuse and move registered PNGs and keep the catalog entry | Extend the single-frame PNG path to SVG and reopen after removing the last placement. |
| [4B.1 · Library boundaries](editor.md#unit-4b-1 "Acceptance and verification for Library boundaries") | Rework | Read public properties and override colors locally | Add publication and selection of components and tokens themselves. |
| [4B.2 · Locked restoration](editor.md#unit-4b-2 "Acceptance and verification for Locked restoration") | Keep | Review locked origin and commit before requesting restoration | Check exact restoration with an empty cache, refusal, failure, reopen and overrides. |
| [4C.1 · Git project access](editor.md#unit-4c-1 "Acceptance and verification for Git project access") | Keep | GitHub clone, empty remote setup and separate trust consent | Check connection, cancellation, permission changes and preservation of existing remotes. |
| [4C.2 · Review changes](editor.md#unit-4c-2 "Acceptance and verification for Review changes") | Rework | Separate cancellation and expiry on one call | Distinguish shared extraction, caller changes and expectation edits in review. |
| [4C.3 · Partial staging](editor.md#unit-4c-3 "Acceptance and verification for Partial staging") | Rework | Stage properties of a single outcome together | Identify dependent edits so staging cannot strand new references. |
| [4C.4 · Commit and push](editor.md#unit-4c-4 "Acceptance and verification for Commit and push") | Rework | Review the index and commit locally | Add push, rejection and retry while retaining the existing commit. |
| [4C.5 · Merge choices](editor.md#unit-4c-5 "Acceptance and verification for Merge choices") | Rework | Merge outcomes and choose conflicts with matching call structures | Detect extractions that change structure and reconcile resolution state with reopened content. |
| [4C.6 · Incomplete saves](editor.md#unit-4c-6 "Acceptance and verification for Incomplete saves") | Keep | Keep the last document when a source temporarily disappears | Check diagnostics and recovery when only part of an extraction reaches disk. |
| [4C.7 · Rapid changes](editor.md#unit-4c-7 "Acceptance and verification for Rapid changes") | Keep | Coalesce events and reread on overflow | Compare the last saved revision with the display after a branch change. |
| [4C.8 · Concurrent local edits](editor.md#unit-4c-8 "Acceptance and verification for Concurrent local edits") | Keep | Defer replacement during edits and pause autosave on conflict | Check simultaneous edits including uses outside the viewport. |
| [4D.1 · In-app session](editor.md#unit-4d-1 "Acceptance and verification for In-app session") | Rework | Current project information and connection settings | Connect and disconnect a live CLI session limited to the approved project and visit. |
| [4D.2 · External MCP consent](editor.md#unit-4d-2 "Acceptance and verification for External MCP consent") | Rework | Read consent and revocation per connection | Bind a live connection to its project and deny access before consent and after revocation. |
| [4D.3 · MCP without the app](editor.md#unit-4d-3 "Acceptance and verification for MCP without the app") | Rework | Headless reads of saved Flows and hashes in trusted projects | Connect saved expectation checks to evaluated paths. Deny writes and live selection access. |
| [4D.4 · Evidence for a visit](editor.md#unit-4d-4 "Acceptance and verification for Evidence for a visit") | Rework | Inspect saved revisions and sources per call in a visit | Provide matching expected and actual path evidence in the app and external MCP after edits. |
| [4D.5 · Proposal review](editor.md#unit-4d-5 "Acceptance and verification for Proposal review") | Rework | Scoped permission, lock and text comparison | Extend screen-only review to return notices and shared impact before approval. |
| [4D.8 · Shared task skills](editor.md#unit-4d-8 "Acceptance and verification for Shared task skills") | Rework | Bilingual task skills and permitted tool discovery | Update examples and permission-aware guidance in both entry points from Scenario authoring to intent comparison. |
| [4D.9 · Skill installation](editor.md#unit-4d-9 "Acceptance and verification for Skill installation") | Keep | Install both languages and protect user edits | Check concurrent edits and recovery during replacement and removal. |
| [4D.10 · Editing while streaming](editor.md#unit-4d-10 "Acceptance and verification for Editing while streaming") | Rework | Bound host response reads | Connect the app receiver and measure input latency and memory while streaming. |

<a id="remaining"></a>

## Outside the drafts

Three of the original 60 launch units have no draft in this set. All groups below are outside the 57 decisions.

### Original launch scope · 3

[4D.6 · Approved edit](editor.md#unit-4d-6 "Acceptance and verification for Approved edit") · [4D.7 · Undo agent edits](editor.md#unit-4d-7 "Acceptance and verification for Undo agent edits") · [4D.11 · Release integration](editor.md#unit-4d-11 "Acceptance and verification for Release integration")

### Original later scope · 7

[4A.4 · Inline vectors](editor.md#unit-4a-4 "Acceptance and verification for Inline vectors") · [4A.5 · Replace media](editor.md#unit-4a-5 "Acceptance and verification for Replace media") · [4A.6 · Sound in a Flow](editor.md#unit-4a-6 "Acceptance and verification for Sound in a Flow") · [4A.7 · Video controls](editor.md#unit-4a-7 "Acceptance and verification for Video controls") · [4B.3 · Project exports](editor.md#unit-4b-3 "Acceptance and verification for Project exports") · [4B.4 · Combine packages](editor.md#unit-4b-4 "Acceptance and verification for Combine packages") · [4B.5 · Package updates](editor.md#unit-4b-5 "Acceptance and verification for Package updates")

### New launch units · 7

[2A.4 · Actions and contracts](engine.md#unit-2a-4 "Acceptance and verification for Actions and contracts") · [2A.5 · Preserve expected paths](engine.md#unit-2a-5 "Acceptance and verification for Preserve expected paths") · [2B.4 · Resolve visible paths](engine.md#unit-2b-4 "Acceptance and verification for Resolve visible paths") · [3B.5 · Author a Scenario](editor.md#unit-3b-5 "Acceptance and verification for Author a Scenario") · [3B.6 · Compose a User Flow](editor.md#unit-3b-6 "Acceptance and verification for Compose a User Flow") · [3B.7 · Extract a shared Flow](editor.md#unit-3b-7 "Acceptance and verification for Extract a shared Flow") · [3C.4 · Compare design intent](editor.md#unit-3c-4 "Acceptance and verification for Compare design intent")
