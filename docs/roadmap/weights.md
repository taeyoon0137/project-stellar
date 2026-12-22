# Implementation PRs and weights

**English** · [한국어](weights.ko.md "구현 PR 단위와 가중치 한국어판") · [Tasks and dependencies](README.md#dependencies "Find prerequisite results") · [Totals](#totals "Initial release and full product scope") · [PR evidence](coverage.md#features "See what counted") · [Investigations](#investigations "Share of the four investigations") · [Unit shares](#unit-shares "Contribution to launch and full product progress")

**[Baseline r2](coverage.md#design-process "Decision on the design process and work table")** · The [engine tables](engine.md "Investigations, storage, evaluation and recovery") and [editor tables](editor.md "Editing, reuse and collaboration") group work by independently reviewable outcome. **Share** describes how much of the scope a unit represents. Calculate **progress** from the points of verified units merged into `develop`. Adding rounded percentages can introduce rounding errors.

The [previous r1 baseline](https://github.com/taeyoon0137/project-stellar/pull/7 "Original rows and estimates") had 60 launch units worth 667 points and 67 full-product units worth 753. This revision retains all IDs and weights and adds seven launch units worth 63 points. Earlier reports keep their original baseline. Track the [draft review](draft-review.md#summary "What to keep or rework in the 57 drafts and what is missing") separately from merge evidence.

<a id="selection"></a>

## Choosing a unit

1. Check the parent task’s dependencies. Before implementation, pick **one row** with an acceptance condition and verification method. If a [PR already owns it](coverage.md#features "Assignments and credited results"), finish the work in that PR. Keep the PR open until it meets the full condition.
2. Under [live file updates](editor.md#task-3d "The experience both rows must deliver"), review [showing a valid save](editor.md#unit-3d-1 "Indicate the location and preserve selection and zoom") and [resuming editing](editor.md#unit-3d-2 "Continue editing on top of the saved change") separately. Showing new text while losing the selection fails the first row. Preserving selection earns no separate points.
3. If a row is too large to review, propose a split before implementation. Map old IDs to new ones and explain conditions, dependencies, verification, estimates and changes to credited work. Update both editions, the baseline version and totals in an approved [support PR](coverage.md#support "Review scope changes separately from implementation"). Retain the parent for totals only. Keep earlier reports on their original baseline. Follow the same process for changes to IDs, conditions or weights even if the row stays intact.

<a id="scale"></a>

## Estimation

A weight estimates the relative size of one outcome in points. Multiply workload W by difficulty D. Choose the highest applicable level on each axis needed to demonstrate the outcome. Estimate existing capabilities as if implementing them from scratch. Points do not predict working hours or remaining days.

**Unit share (%) = unit points ÷ total points in scope × 100**

[Saving a Flow before drawing a screen](engine.md#unit-2a-1 "Verify the document model and storage together") connects the model to storage and uses controlled inputs. Its weight is 3 × 2 = 6 points. Its launch share is 6 ÷ 730 × 100 = 0.82%. Verification and merge increase launch progress by about 0.82 percentage points.

| Axis | Value | Basis |
| --- | ---: | --- |
| W | 2 | Cover the behavior and its edge cases in one module. |
| W | 3 | Integrate multiple modules or interfaces. |
| W | 5 | Work across processes, the operating system or the running app. |
| D | 2 | Verify controlled inputs, state transitions and exceptions. |
| D | 3 | Verify concurrency, permissions, recovery or operating system behavior. |

<a id="totals"></a>

## Scope for review

The full product includes the initial release. The [assets and media](editor.md#task-4a "Basic reuse and media behavior") and [design packages](editor.md#task-4b "Basic libraries and whole projects as packages") tables identify the launch subset. [In-app agents, external MCP and shared skills](acceptance.md#policy "Session and permission checks at launch") are all required at launch.

<a id="revision"></a>

### Additions and prerequisites

Existing units gain cases for the same outcomes. Each addition covers a separate result. Estimates cover module integration for sources and resolution, app interaction for editing and comparison, and recovery from interrupted saves for extraction.

| New outcome | Required input | Added points |
| --- | --- | ---: |
| [2A.4 · Actions and contracts](engine.md#unit-2a-4 "Acceptance and verification for Actions and contracts") | Screenless Flow and stable references | 3 × 2 = 6 |
| [2A.5 · Preserve expected paths](engine.md#unit-2a-5 "Acceptance and verification for Preserve expected paths") | Source with identifiable Actions | 3 × 2 = 6 |
| [2B.4 · Resolve visible paths](engine.md#unit-2b-4 "Acceptance and verification for Resolve visible paths") | Visits that distinguish Invocation from Handoff | 3 × 2 = 6 |
| [3B.5 · Author a Scenario](editor.md#unit-3b-5 "Acceptance and verification for Author a Scenario") | An editor that saves and reopens Actions and expectations | 5 × 2 = 10 |
| [3B.6 · Compose a User Flow](editor.md#unit-3b-6 "Acceptance and verification for Compose a User Flow") | Scenarios for the same task and their visible paths | 5 × 2 = 10 |
| [3B.7 · Extract a shared Flow](editor.md#unit-3b-7 "Acceptance and verification for Extract a shared Flow") | Overlaid paths and recoverable multi-file saves | 5 × 3 = 15 |
| [3C.4 · Compare design intent](editor.md#unit-3c-4 "Acceptance and verification for Compare design intent") | Preserved expectations and a fresh run after extraction | 5 × 2 = 10 |

### Totals by parent task

| Parent task and work table | Launch rows | Points | Launch share | All rows | Points | Full share |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") | 5 | 30 | 4.11% | 5 | 30 | 3.68% |
| [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") | 4 | 22 | 3.01% | 4 | 22 | 2.70% |
| [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") | 7 | 42 | 5.75% | 7 | 42 | 5.15% |
| [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") | 3 | 22 | 3.01% | 3 | 22 | 2.70% |
| [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.") | 3 | 45 | 6.16% | 3 | 45 | 5.51% |
| [3A · Basic editing](editor.md#task-3a "Create a Git project and edit a screen, component and element.") | 8 | 100 | 13.70% | 8 | 100 | 12.25% |
| [3B · Three editing modes](editor.md#task-3b "Keep the same visit selected across Scenario, User Flow and Flow.") | 7 | 75 | 10.27% | 7 | 75 | 9.19% |
| [3C · Experience review](editor.md#task-3c "Compare what people can do after success, cancellation and expiry.") | 4 | 41 | 5.62% | 4 | 41 | 5.02% |
| [3D · Live file updates](editor.md#task-3d "Show the latest valid saved change at the current visit.") | 2 | 30 | 4.11% | 2 | 30 | 3.68% |
| [4A · Assets and media](editor.md#task-4a "Reuse imported assets and replace a source without replacing the element.") | 3 | 26 | 3.56% | 7 | 76 | 9.31% |
| [4B · Design packages](editor.md#task-4b "Reuse a verification Flow and a design system across projects.") | 2 | 21 | 2.88% | 5 | 57 | 6.99% |
| [4C · Git collaboration](editor.md#task-4c "Review and merge independent edits by user path.") | 8 | 111 | 15.21% | 8 | 111 | 13.60% |
| [4D · Agent collaboration](editor.md#task-4d "Review an edit with evidence and control its approval and undo.") | 11 | 165 | 22.60% | 11 | 165 | 20.22% |
| **Total** | **67** | **730** | **100%** | **74** | **816** | **100%** |

Shares are rounded to two decimal places. Exclude [four investigations](README.md#first "Examples, integration history, readers and measurement"), documentation, tooling and other support work. Also exclude [optional and deferred decisions](README.md#optional "Capabilities outside the required experience").

<a id="unit-shares"></a>

## Shares by work unit

The **initial release** has 730 points and the **full product** has 816. Each total represents 100% of its own scope. The parent column uses the full weight of that task. Rows outside the initial release show “Later” in the launch column. Follow a unit name to see its acceptance condition and verification method.

[Shared engine](#shares-2 "View unit shares for Shared engine") · [Editor](#shares-3 "View unit shares for Editor") · [Reuse and collaboration](#shares-4 "View unit shares for Reuse and collaboration")

<a id="investigations"></a>

### Investigations

Each of the four investigations represents 25% by count. Divide the number finished by four to report investigation progress. Keep this count separate from effort estimates and product progress.

| Investigation | Share by count | Launch share | Full product share |
| --- | ---: | ---: | ---: |
| [S-flow-examples · Caller examples](engine.md#unit-s-flow-examples "Acceptance and verification for Caller examples") | 25% | 0% | 0% |
| [S-storage-review · Branch comparison](engine.md#unit-s-storage-review "Acceptance and verification for Branch comparison") | 25% | 0% | 0% |
| [S-reader-audit · Reader comparison](engine.md#unit-s-reader-audit "Acceptance and verification for Reader comparison") | 25% | 0% | 0% |
| [S-measurement · Measurement plan](engine.md#unit-s-measurement "Acceptance and verification for Measurement plan") | 25% | 0% | 0% |

<a id="shares-2"></a>

### Shared engine

| Unit | Launch share | Full product share | Share of parent | Calculation |
| --- | ---: | ---: | ---: | ---: |
| [2A.1 · Screenless Flow](engine.md#unit-2a-1 "Acceptance and verification for Screenless Flow") | 0.82% | 0.74% | 20.00% | 3 × 2 = 6 |
| [2A.2 · Stable references](engine.md#unit-2a-2 "Acceptance and verification for Stable references") | 0.82% | 0.74% | 20.00% | 3 × 2 = 6 |
| [2A.3 · Version compatibility](engine.md#unit-2a-3 "Acceptance and verification for Version compatibility") | 0.82% | 0.74% | 20.00% | 3 × 2 = 6 |
| [2A.4 · Actions and contracts](engine.md#unit-2a-4 "Acceptance and verification for Actions and contracts") | 0.82% | 0.74% | 20.00% | 3 × 2 = 6 |
| [2A.5 · Preserve expected paths](engine.md#unit-2a-5 "Acceptance and verification for Preserve expected paths") | 0.82% | 0.74% | 20.00% | 3 × 2 = 6 |
| [2B.1 · Outcome routing](engine.md#unit-2b-1 "Acceptance and verification for Outcome routing") | 0.55% | 0.49% | 18.18% | 2 × 2 = 4 |
| [2B.2 · Visit resolution](engine.md#unit-2b-2 "Acceptance and verification for Visit resolution") | 0.82% | 0.74% | 27.27% | 3 × 2 = 6 |
| [2B.3 · Scoped edits](engine.md#unit-2b-3 "Acceptance and verification for Scoped edits") | 0.82% | 0.74% | 27.27% | 3 × 2 = 6 |
| [2B.4 · Resolve visible paths](engine.md#unit-2b-4 "Acceptance and verification for Resolve visible paths") | 0.82% | 0.74% | 27.27% | 3 × 2 = 6 |
| [2C.1 · Value origins](engine.md#unit-2c-1 "Acceptance and verification for Value origins") | 0.82% | 0.74% | 14.29% | 3 × 2 = 6 |
| [2C.2 · Incremental layout](engine.md#unit-2c-2 "Acceptance and verification for Incremental layout") | 0.82% | 0.74% | 14.29% | 3 × 2 = 6 |
| [2C.3 · Drawing and selection](engine.md#unit-2c-3 "Acceptance and verification for Drawing and selection") | 0.82% | 0.74% | 14.29% | 3 × 2 = 6 |
| [2C.4 · Preview and inspection](engine.md#unit-2c-4 "Acceptance and verification for Preview and inspection") | 0.82% | 0.74% | 14.29% | 3 × 2 = 6 |
| [2C.5 · Large container edits](engine.md#unit-2c-5 "Acceptance and verification for Large container edits") | 0.82% | 0.74% | 14.29% | 3 × 2 = 6 |
| [2C.6 · Variant switching](engine.md#unit-2c-6 "Acceptance and verification for Variant switching") | 0.82% | 0.74% | 14.29% | 3 × 2 = 6 |
| [2C.7 · Pan render graph](engine.md#unit-2c-7 "Acceptance and verification for Pan render graph") | 0.82% | 0.74% | 14.29% | 3 × 2 = 6 |
| [2D.1 · Component details](engine.md#unit-2d-1 "Acceptance and verification for Component details") | 1.37% | 1.23% | 45.45% | 5 × 2 = 10 |
| [2D.2 · Definitions and uses](engine.md#unit-2d-2 "Acceptance and verification for Definitions and uses") | 0.82% | 0.74% | 27.27% | 3 × 2 = 6 |
| [2D.3 · Source handoff](engine.md#unit-2d-3 "Acceptance and verification for Source handoff") | 0.82% | 0.74% | 27.27% | 3 × 2 = 6 |
| [2E.1 · Consistent recovery](engine.md#unit-2e-1 "Acceptance and verification for Consistent recovery") | 2.05% | 1.84% | 33.33% | 5 × 3 = 15 |
| [2E.2 · External edits during recovery](engine.md#unit-2e-2 "Acceptance and verification for External edits during recovery") | 2.05% | 1.84% | 33.33% | 5 × 3 = 15 |
| [2E.3 · Save latency](engine.md#unit-2e-3 "Acceptance and verification for Save latency") | 2.05% | 1.84% | 33.33% | 5 × 3 = 15 |

<a id="shares-3"></a>

### Editor

| Unit | Launch share | Full product share | Share of parent | Calculation |
| --- | ---: | ---: | ---: | ---: |
| [3A.1 · Project creation](editor.md#unit-3a-1 "Acceptance and verification for Project creation") | 2.05% | 1.84% | 15.00% | 5 × 3 = 15 |
| [3A.2 · Screen composition](editor.md#unit-3a-2 "Acceptance and verification for Screen composition") | 1.37% | 1.23% | 10.00% | 5 × 2 = 10 |
| [3A.3 · Selection and geometry](editor.md#unit-3a-3 "Acceptance and verification for Selection and geometry") | 1.37% | 1.23% | 10.00% | 5 × 2 = 10 |
| [3A.4 · Layout and style](editor.md#unit-3a-4 "Acceptance and verification for Layout and style") | 1.37% | 1.23% | 10.00% | 5 × 2 = 10 |
| [3A.5 · Text and focus](editor.md#unit-3a-5 "Acceptance and verification for Text and focus") | 2.05% | 1.84% | 15.00% | 5 × 3 = 15 |
| [3A.6 · Instance overrides](editor.md#unit-3a-6 "Acceptance and verification for Instance overrides") | 1.37% | 1.23% | 10.00% | 5 × 2 = 10 |
| [3A.7 · Save recovery](editor.md#unit-3a-7 "Acceptance and verification for Save recovery") | 2.05% | 1.84% | 15.00% | 5 × 3 = 15 |
| [3A.8 · Canvas responsiveness](editor.md#unit-3a-8 "Acceptance and verification for Canvas responsiveness") | 2.05% | 1.84% | 15.00% | 5 × 3 = 15 |
| [3B.1 · Flow before screens](editor.md#unit-3b-1 "Acceptance and verification for Flow before screens") | 1.37% | 1.23% | 13.33% | 5 × 2 = 10 |
| [3B.2 · Visit across modes](editor.md#unit-3b-2 "Acceptance and verification for Visit across modes") | 1.37% | 1.23% | 13.33% | 5 × 2 = 10 |
| [3B.3 · Edit across modes](editor.md#unit-3b-3 "Acceptance and verification for Edit across modes") | 1.37% | 1.23% | 13.33% | 5 × 2 = 10 |
| [3B.4 · Find a call](editor.md#unit-3b-4 "Acceptance and verification for Find a call") | 1.37% | 1.23% | 13.33% | 5 × 2 = 10 |
| [3B.5 · Author a Scenario](editor.md#unit-3b-5 "Acceptance and verification for Author a Scenario") | 1.37% | 1.23% | 13.33% | 5 × 2 = 10 |
| [3B.6 · Compose a User Flow](editor.md#unit-3b-6 "Acceptance and verification for Compose a User Flow") | 1.37% | 1.23% | 13.33% | 5 × 2 = 10 |
| [3B.7 · Extract a shared Flow](editor.md#unit-3b-7 "Acceptance and verification for Extract a shared Flow") | 2.05% | 1.84% | 20.00% | 5 × 3 = 15 |
| [3C.1 · Outcome preview](editor.md#unit-3c-1 "Acceptance and verification for Outcome preview") | 1.37% | 1.23% | 24.39% | 5 × 2 = 10 |
| [3C.2 · Accessible choices](editor.md#unit-3c-2 "Acceptance and verification for Accessible choices") | 2.05% | 1.84% | 36.59% | 5 × 3 = 15 |
| [3C.3 · Preview isolation](editor.md#unit-3c-3 "Acceptance and verification for Preview isolation") | 0.82% | 0.74% | 14.63% | 3 × 2 = 6 |
| [3C.4 · Compare design intent](editor.md#unit-3c-4 "Acceptance and verification for Compare design intent") | 1.37% | 1.23% | 24.39% | 5 × 2 = 10 |
| [3D.1 · Visible external save](editor.md#unit-3d-1 "Acceptance and verification for Visible external save") | 2.05% | 1.84% | 50.00% | 5 × 3 = 15 |
| [3D.2 · Continue editing](editor.md#unit-3d-2 "Acceptance and verification for Continue editing") | 2.05% | 1.84% | 50.00% | 5 × 3 = 15 |

<a id="shares-4"></a>

### Reuse and collaboration

| Unit | Launch share | Full product share | Share of parent | Calculation |
| --- | ---: | ---: | ---: | ---: |
| [4A.1 · Direct fills](editor.md#unit-4a-1 "Acceptance and verification for Direct fills") | 1.37% | 1.23% | 13.16% | 5 × 2 = 10 |
| [4A.2 · Token references](editor.md#unit-4a-2 "Acceptance and verification for Token references") | 0.82% | 0.74% | 7.89% | 3 × 2 = 6 |
| [4A.3 · Imported assets](editor.md#unit-4a-3 "Acceptance and verification for Imported assets") | 1.37% | 1.23% | 13.16% | 5 × 2 = 10 |
| [4A.4 · Inline vectors](editor.md#unit-4a-4 "Acceptance and verification for Inline vectors") | Later | 1.23% | 13.16% | 5 × 2 = 10 |
| [4A.5 · Replace media](editor.md#unit-4a-5 "Acceptance and verification for Replace media") | Later | 1.23% | 13.16% | 5 × 2 = 10 |
| [4A.6 · Sound in a Flow](editor.md#unit-4a-6 "Acceptance and verification for Sound in a Flow") | Later | 1.84% | 19.74% | 5 × 3 = 15 |
| [4A.7 · Video controls](editor.md#unit-4a-7 "Acceptance and verification for Video controls") | Later | 1.84% | 19.74% | 5 × 3 = 15 |
| [4B.1 · Library boundaries](editor.md#unit-4b-1 "Acceptance and verification for Library boundaries") | 0.82% | 0.74% | 10.53% | 3 × 2 = 6 |
| [4B.2 · Locked restoration](editor.md#unit-4b-2 "Acceptance and verification for Locked restoration") | 2.05% | 1.84% | 26.32% | 5 × 3 = 15 |
| [4B.3 · Project exports](editor.md#unit-4b-3 "Acceptance and verification for Project exports") | Later | 0.74% | 10.53% | 3 × 2 = 6 |
| [4B.4 · Combine packages](editor.md#unit-4b-4 "Acceptance and verification for Combine packages") | Later | 1.84% | 26.32% | 5 × 3 = 15 |
| [4B.5 · Package updates](editor.md#unit-4b-5 "Acceptance and verification for Package updates") | Later | 1.84% | 26.32% | 5 × 3 = 15 |
| [4C.1 · Git project access](editor.md#unit-4c-1 "Acceptance and verification for Git project access") | 2.05% | 1.84% | 13.51% | 5 × 3 = 15 |
| [4C.2 · Review changes](editor.md#unit-4c-2 "Acceptance and verification for Review changes") | 0.82% | 0.74% | 5.41% | 3 × 2 = 6 |
| [4C.3 · Partial staging](editor.md#unit-4c-3 "Acceptance and verification for Partial staging") | 2.05% | 1.84% | 13.51% | 5 × 3 = 15 |
| [4C.4 · Commit and push](editor.md#unit-4c-4 "Acceptance and verification for Commit and push") | 2.05% | 1.84% | 13.51% | 5 × 3 = 15 |
| [4C.5 · Merge choices](editor.md#unit-4c-5 "Acceptance and verification for Merge choices") | 2.05% | 1.84% | 13.51% | 5 × 3 = 15 |
| [4C.6 · Incomplete saves](editor.md#unit-4c-6 "Acceptance and verification for Incomplete saves") | 2.05% | 1.84% | 13.51% | 5 × 3 = 15 |
| [4C.7 · Rapid changes](editor.md#unit-4c-7 "Acceptance and verification for Rapid changes") | 2.05% | 1.84% | 13.51% | 5 × 3 = 15 |
| [4C.8 · Concurrent local edits](editor.md#unit-4c-8 "Acceptance and verification for Concurrent local edits") | 2.05% | 1.84% | 13.51% | 5 × 3 = 15 |
| [4D.1 · In-app session](editor.md#unit-4d-1 "Acceptance and verification for In-app session") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.2 · External MCP consent](editor.md#unit-4d-2 "Acceptance and verification for External MCP consent") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.3 · MCP without the app](editor.md#unit-4d-3 "Acceptance and verification for MCP without the app") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.4 · Evidence for a visit](editor.md#unit-4d-4 "Acceptance and verification for Evidence for a visit") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.5 · Proposal review](editor.md#unit-4d-5 "Acceptance and verification for Proposal review") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.6 · Approved edit](editor.md#unit-4d-6 "Acceptance and verification for Approved edit") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.7 · Undo agent edits](editor.md#unit-4d-7 "Acceptance and verification for Undo agent edits") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.8 · Shared task skills](editor.md#unit-4d-8 "Acceptance and verification for Shared task skills") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.9 · Skill installation](editor.md#unit-4d-9 "Acceptance and verification for Skill installation") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.10 · Editing while streaming](editor.md#unit-4d-10 "Acceptance and verification for Editing while streaming") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |
| [4D.11 · Release integration](editor.md#unit-4d-11 "Acceptance and verification for Release integration") | 2.05% | 1.84% | 9.09% | 5 × 3 = 15 |

<a id="credit"></a>

## Share and credited progress

[Displaying an external save](editor.md#unit-3d-1 "Visible feedback after a save from another tool") carries 15 points. Its shares are 15/730 (2.05%) at launch, 15/816 (1.84%) for the full product, 15/30 (50%) for the parent and 15/15 for the row. Credit is zero at every level until verified and merged. This is a calculation example.

- Count a row once, after verifying every condition and merging into `develop`. List open PRs and work without [a decision and evidence](coverage.md#report "Compare the PR with the merge record") separately. Rows beyond launch count only toward the full product.
- Compare IDs, weights and merge evidence during review. The current [PR body validator](../../tools/xtask/src/pr_body.rs "Decision structure and WBS evidence checks") does not detect duplicate roadmap IDs or calculate points.
- [First use](acceptance.md#first-use "Complete sign-up independently"), [launch](acceptance.md#release "Collaboration, performance and recovery in the app") and [product acceptance](acceptance.md#product "Test packages and collaboration together") also require their respective end-to-end checks. Keep each decision open until those checks pass, even if all individual PRs have merged.
