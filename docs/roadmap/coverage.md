# Pull requests and evidence

**English** · [한국어](coverage.ko.md "PR별 검증 범위와 집계 방법") · [Roadmap](README.md#dependencies "See task prerequisites") · [Work tables](weights.md#selection "Choose one implementation outcome") · [Review format](#report "What to share with the owner")

<a id="features"></a>

## Implementation work

At [develop · 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "Revision used for the initial evidence review"), no merged PR has been credited to the [original work tables](weights.md#totals "Relative scope by product task"). The [engineering record](implementation.md#coverage "Scope of earlier work and limits of the evidence") includes verified work in the core. Reuse it where the same inputs and outcome can be established. The first end-to-end review still needs an empty project, concrete paths, shared extraction, an isolated cancellation edit and a successful reopen.

The [review of 57 local drafts](draft-review.md#summary "Reusable parts and reasons to rework each draft") based on [develop · b5f375cd](https://github.com/taeyoon0137/project-stellar/commit/b5f375cd8464449a88f0bafe63105d75c0d3ee3f "Development baseline for the 57 drafts") identifies **24 candidates for reuse and 33 for rework**. These counts describe draft coverage. The table below tracks verified user outcomes and credit on `develop` separately.

Record a PR link here when it exists. Before opening a PR, identify the proposed change by branch and reviewed revision. Update the existing entry when adding evidence. An assignment has one owner PR. Check the table and the decisions in `origin/develop` before assigning an ID.

| Work table row | PR and comparison base | Evidence and limits | Next pass condition | Credited points |
| --- | --- | --- | --- | ---: |
| No implementation credit at the initial baseline | — | [Initial evidence](README.md#baseline "What was checked on the baseline and local branches") | [Compare expectations across extraction](engine.md#unit-s-flow-examples "Prepare the shared example before evaluating storage") | 0 |
| [2A.1 · Screenless Flow](engine.md#unit-2a-1 "Screenless Flow") | `feat/screenless-flow-storage` · [a4785750](https://github.com/taeyoon0137/project-stellar/commit/a4785750ad95b8876045dfe41a283437490bbe9a "develop") | [Local verification](../task-reports/V.10.13.md "Screenless Flow · DEV-MAC") · Reopened two callers and one shared definition without a document or cache. The callers retained distinct return locations and undecided expiry text. A stale write was refused. | See the linked report for limits. | 6 |
| [2A.2 · Stable references](engine.md#unit-2a-2 "Stable references") | `feat/stable-flow-references` · [8c9c26a3](https://github.com/taeyoon0137/project-stellar/commit/8c9c26a3ba8b52ca68751be17f96eaa7fd7152b9 "develop") | [Local verification](../task-reports/V.10.14.md "Stable references · DEV-MAC") · Both callers resolved a moved and renamed definition. Breaking one target produced a diagnostic for that caller alone. | See the linked report for limits. | 6 |
| [2A.3 · Version compatibility](engine.md#unit-2a-3 "Version compatibility") | `fix/guard-source-versions` · [55963cc0](https://github.com/taeyoon0137/project-stellar/commit/55963cc006b8ae41de95e1cb7a72e1c541bf4b80 "develop") | [Local verification](../task-reports/V.10.15.md "Version compatibility · DEV-MAC") · Projects without Flows opened without adding one. Unsupported project and Flow versions were refused without rewriting their sources. | See the linked report for limits. | 6 |

<a id="support"></a>

## Supporting decisions

Use one unique `S-` identifier for each new supporting decision. Documentation, investigation and workflow changes earn zero product points. For example, the [roadmap definition](#plan "Scope of the roadmap change itself") is one review covering all of its tables.

<a id="plan"></a>

[S-product-roadmap · Product roadmap and acceptance criteria](README.md#scope "Scope of this documentation review") defines work units, estimates and review rules, including the first-release agent requirements. The [release configuration and checker](acceptance.md#release-gap "Existing restrictions and required product verification") still need to change with the implementation.

[PR #7 · Product roadmap baseline](https://github.com/taeyoon0137/project-stellar/pull/7 "Approved work table and review method") merged at [develop · b5f375cd](https://github.com/taeyoon0137/project-stellar/commit/b5f375cd8464449a88f0bafe63105d75c0d3ee3f "Development baseline for the 57 drafts").

<a id="design-process"></a>

**[S-design-process · Realign experience design and review existing drafts](README.md#first "From discovering paths to hands-on review")** is the approved documentation revision. It aligns the [design process](../design/flow.md#design-process "Edit one source across all modes"), [first hands-on review](acceptance.md#first-use "Compare expected and actual paths"), [review of 57 local drafts](draft-review.md#summary "Reusable parts and reasons to rework each draft") and [work table changes](weights.md#revision "New outcomes and estimates") as one decision. Individual implementations and product credit remain separate decisions.

The following merged decisions predate these IDs. Their original records remain intact.

| Earlier PR | Commit on develop | What the evidence covers |
| --- | --- | --- |
| [PR #1 · Source files and cache](https://github.com/taeyoon0137/project-stellar/pull/1 "Docs: Distinguish project sources from the local chunk cache") | [Merge 8b1916fd](https://github.com/taeyoon0137/project-stellar/commit/8b1916fd2f62ece4529a4af00eb8915b6e8a7a33 "Decision and verification for Source files and cache") | Documented what belongs in Git. Save and reopen behavior still needs verification. |
| [PR #2 · Experience model](https://github.com/taeyoon0137/project-stellar/pull/2 "Docs: Define product experience design around a shared Flow") | [Merge 792abd3d](https://github.com/taeyoon0137/project-stellar/commit/792abd3da1426820d487e9989a109135ed197a32 "Decision and verification for Experience model") | Defined a shared Flow. Editing in three modes remains open. |
| [PR #3 · Bilingual references](https://github.com/taeyoon0137/project-stellar/pull/3 "Docs: Publish English references alongside Korean editions") | [Merge ea2af802](https://github.com/taeyoon0137/project-stellar/commit/ea2af802a0e4661fa021e538f251cb7a456663a5 "Decision and verification for Bilingual references") | Paired both editions and regenerated the project guides. |
| [PR #4 · User journeys](https://github.com/taeyoon0137/project-stellar/pull/4 "Docs: Assess editor readiness through user journeys") | [Merge f038ab40](https://github.com/taeyoon0137/project-stellar/commit/f038ab40ee113270000c7d43ec2d891601fbdfa1 "Decision and verification for User journeys") | Defined sign-up and recovery criteria. Neither journey ran in the app. |
| [PR #5 · PR decisions](https://github.com/taeyoon0137/project-stellar/pull/5 "Chore: Record one decision per pull request") | [Merge 0591946e](https://github.com/taeyoon0137/project-stellar/commit/0591946eab9e62e11aaade379d3d6c0e6e58f160 "Decision and verification for PR decisions") | Established the decision record and preserved engineering evidence requirements. |
| [PR #6 · Development workflow](https://github.com/taeyoon0137/project-stellar/pull/6 "Chore: Use develop as the base for reviewed work") | [Merge 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "Decision and verification for Development workflow") | Established reviewed branches and squash merges into develop. |

<a id="report"></a>

## What to share for each PR

Use the [English PR template](../../.github/pull_request_template.md "Decision, rationale and verification fields"). Give the owner a Korean summary before opening the PR.

- **Decision** — Put `Roadmap: <ID>` on its own line as the first paragraph. Leave a blank line. Link the named unit and state its acceptance condition, prerequisites and change from the parent. Use the immediate parent for a stacked PR.
- **Why** — Explain what the previous revision could not do, why the change belongs together and what remains outside the scope.
- **Verification** — Include base and head revisions, diff, environment, expected and observed behavior, rejection or recovery cases, limits and the next check. For product changes include [agent support](acceptance.md#feature-updates "Review the affected permissions, tools and skills"). For WBS work retain the [engineering evidence](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#12-원자적-작업-패키지-규칙 "One WBS marker, environment and matching report") separately under Verification.

Report the [baseline and shares](weights.md#credit "Estimate, share and credit are separate") for applicable levels. Show the actual credited amount beside the scope. Record the PR and verified revision in both editions. After the squash, confirm the title and decision against `origin/develop`. Track the merge by PR link and commit in the next evidence update. A checked box alone carries no credit.
