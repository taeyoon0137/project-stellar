<!--
  README.md is generated from assets/docs/README.preset.md.
  Edit the English and Korean presets together, then run ./scripts/readme_update.sh.
  The shared hero embeds hero.png or hero.jpg and optional light and dark variants.
-->
<p align="center">
  <a href="${repositoryUrl}" title="Open the Project Stellar repository">
    <img src="../../assets/docs/readme-hero.svg" alt="Project Stellar" width="100%" />
  </a>
</p>

<h1 align="center">Project Stellar</h1>
<p align="center">Stellar. Light, left behind.</p>

<p align="center">
  <a href="../../docs/PROJECT_STELLAR_IMPLEMENTATION_PLAN.md" title="Review implementation tasks and verification requirements"><img src="https://img.shields.io/badge/status-in%20development-4D24E2" alt="status: in development" /></a>
  <a href="../../docs/adr/ADR-0006-windows-support-deferred.md" title="See why Windows support is deferred"><img src="https://img.shields.io/badge/platform-macOS%2026%2B-4D24E2" alt="platform: macOS 26+" /></a>
</p>
<p align="center">
  <a href="https://www.rust-lang.org/" title="Learn about Rust, used for the shared core"><img src="https://img.shields.io/badge/Rust-%23000000?logo=rust&logoColor=%23FFFFFF" alt="Rust" /></a>
  <a href="https://www.swift.org/" title="Learn about Swift, used for the macOS shell"><img src="https://img.shields.io/badge/Swift-%23F05138?logo=swift&logoColor=%23FFFFFF" alt="Swift" /></a>
</p>

<p align="center"><strong>English</strong> · <a href="../../README.ko.md" title="Read the overview in Korean" lang="ko">한국어</a></p>

- [🧭 Purpose](#role "Explore the product experience design model")
- [🚀 Getting started](#getting-started "Check prerequisites and local development commands")
- [🌿 Developing Stellar](#workflow "Review branch, approval, merge and release rules")
- [📚 Documentation](#docs "Browse English and Korean documentation")
- [🛠️ Scripts](#scripts "Find commands for documentation, checks and builds")
- [🗂️ Repository structure](#repository-structure "Locate code, design documents and tooling")

<a id="role"></a>

## 🧭 Purpose

**Stellar is an ultra-high-performance design tool for digital products, from initial planning to visual design and detailed specifications.** A single project captures everything from the policies and business logic that shape the user experience to the layout and behavior of each screen.

**Manage multiple projects in parallel for a single product.** Git branches and worktrees let you work on each project independently, track dependencies across projects, and review and merge changes.

**Stellar is optimized for working with AI agents.** The AI agents you already use work in Stellar, too. You can lead the entire project, from planning and design to detailed specifications. Your agents read and edit the same project and carry your design decisions through to implementation.

The [Flow design model](../../docs/design/flow.md "Explore Flow, User Flow and Scenario in English") describes the editing experience we are building.

- Define a **Flow** around one purpose, then design the screens it needs one at a time. Follow one path in **Scenario** or compare paths and branches in **User Flow**. Edits in all three views belong to the same design.
- A project can become a reusable design package. A team could share an identity verification Flow across products or supply components and tokens through a design system.
- Screens, components and individual UI elements have distinct roles. Typed CSS properties describe layout and appearance. When an underlying rule affects the experience, design what people see, what they can do and how they can recover.
- Git and agents support collaboration. The goal is to review the effect of a change on a task, down to individual objects and properties. The CLI and MCP let tools work with the same design. A JSON or YAML handoff should preserve the connections and identify open decisions.

The [initial release goals](../../docs/roadmap/acceptance.md#policy "In-app agents, external MCP and shared skills") include an in-app agent and external MCP access. They share task skills and require separate permissions. [Update tools and skills together](../../docs/roadmap/acceptance.md#feature-updates "Review coverage when adding, changing or removing a feature") as features evolve.

Stellar targets 5–10 ms from an input event to GPU submission and scheduling presentation of the updated frame. This is an engineering target. The [performance contract](../../docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#6-interaction-performance-contract "See how Stellar measures input response time") defines what to measure.

The collaboration model is asynchronous and uses Git. Hosted documents, a real-time coediting service and a first-party AI model are outside the scope of Stellar.

<a id="getting-started"></a>

## 🚀 Getting started

**In development.** The repository includes a shared Rust core, a native macOS shell, the `stellar` command and an MCP bridge. You can inspect a saved project with the CLI and preview edits with `apply --dry-run`. The three editing views and reusable Flow packages above describe product requirements. See the [implementation records](../../planning/task-status.yaml "Inspect the status recorded for each task") and [task reports](../../docs/task-reports/ "Read task reports and verification evidence") for progress and evidence.

Development currently targets Apple silicon with macOS 26 or later. The [platform support decision](../../docs/adr/ADR-0006-windows-support-deferred.md "See why Windows support is deferred") defers Windows support. The core remains platform independent.

Install Xcode 26 or later with the macOS 26 SDK and the Rust toolchain pinned in [the Rust configuration](../../rust-toolchain.toml "Check the pinned Rust version and components") (1.96.0). When a change calls for the full workspace or macOS Debug smoke checks, run the corresponding command from the repository root. The Xcode project builds `stellar-ffi` with Cargo.

```bash
cargo xtask check-core
./scripts/macos/smoke.sh
```

Enable the repository’s local Git hooks once per clone.

```bash
git config core.hooksPath .githooks
```

<a id="workflow"></a>

## 🌿 Developing Stellar

Start with the [product roadmap](../../docs/roadmap/README.md#first "Choose a starting task and review its evidence"). Check [dependencies](../../docs/roadmap/README.md#dependencies "Find the prerequisites for the next change") and the [handoff](../../docs/roadmap/README.md#resume "Resume from the last verified result") before taking over a feature.

This workflow applies to the Stellar source repository. New design projects created in Stellar still start on `main`.

Branches, pull requests and releases follow the [shared workflow](https://github.com/taeyoon0137/configs/blob/v0.1.2/docs/WORKFLOW.md "Branch and release rules shared by the owner's repositories"). The table below adds the rules that apply only to Stellar.

| Step | Rule |
| --- | --- |
| Branch | Branch from the latest `develop`. `develop` is the default branch and changes only through PRs. Use `feat/`, `fix/`, `refactor/`, `test/`, `docs/` or `chore/` with a lowercase hyphenated name. Keep history linear. |
| Approval | Commit only within the explicitly approved scope. Owner approval of a [reviewed change](../../docs/roadmap/README.md#review "Review material and actions covered by approval") covers pushing it, opening its PR and merging into `develop`. Honor narrower instructions. History rewrites require separate approval. |
| Commit | Write code, commits and PRs in English. Capitalize the type and first word of the summary, as in `Docs: Clarify the editing workflow`. |
| Pull request | Choose [one work table row](../../docs/roadmap/weights.md#selection "Scope and acceptance of an implementation PR") per implementation PR. Keep follow-up commits in the same PR. Use a separate support ID for documentation or tooling. Match the title type to the branch. Start **Decision** with `Roadmap: <ID>`, leave a blank line and explain the change. Add **Why** and **Verification** using the [review guide](../../docs/roadmap/coverage.md#report "Scope, evidence and credited progress"). |
| Merge | Recheck the base and head SHAs and the diff from a clean working tree. Squash approved prerequisites first, preserving the PR title with its number and the body in `develop`. GitHub deletes the merged branch. Present any change to the reviewed content for review again. |
| Release | Only on an explicit release request. Raise `MARKETING_VERSION` in a PR, then run the [Release workflow](../../.github/workflows/release.yml "Checks, tag and GitHub Release") on `develop`. It fast-forwards `main`, tags the commit and creates a GitHub Release. It does not build or attach the app. Do not open PRs into `main` or push to it. |

Use the [PR template](../../.github/pull_request_template.md "Record the decision, rationale and verification"). For WBS work, add a separate `WBS: <ID>` line to the commit body and the PR Verification section. Include the verification environment and a link to the matching report in the PR. Review final decisions with `git log origin/develop`.

Choose local checks for the risks in the change. Reuse passing results while inputs and environment stay the same. The [bootstrap workflow](../../.github/workflows/bootstrap.yml "Review manual workflow triggers and checks") runs only on manual request. The [Policy workflow](../../.github/workflows/policy.yml "Base branch, branch name, title and body checks") is the only automatic run. It checks each PR and must pass before a merge. Leave other automatic runs off unless the owner requests them. Skipped checks provide no evidence.

<a id="docs"></a>

## 📚 Documentation

English is the reference language for public documentation. Both editions are updated together.

| Topic | English | 한국어 |
| --- | --- | --- |
| Project overview | This page | [프로젝트 개요](../../README.ko.md "Read the overview in Korean") |
| Product experience, Flow and packages | [Design model](../../docs/design/flow.md "Explore Flow, User Flow and Scenario in English") | [제품 사용자 경험 설계](../../docs/design/flow.ko.md "Read the Flow design model in Korean") |
| Priorities, progress and release scope | [Product roadmap](../../docs/roadmap/README.md "Review tasks, evidence and release criteria in English") | [제품 로드맵](../../docs/roadmap/README.ko.md "Review tasks, evidence and release criteria in Korean") |
| Acceptance criteria and priorities | [Product work plan](../../docs/design/product-plan.md "Read the product acceptance criteria and work plan in English") | [제품 작업 계획](../../docs/design/product-plan.ko.md "Read the product acceptance criteria and work plan in Korean") |
| Architecture and performance | [Technical architecture](../../docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md "Read the English architecture and performance requirements") | [기술 아키텍처](../../docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md "Read the Korean architecture and performance requirements") |
| CLI and MCP | [Command guide](../../docs/guides/stellar-cli.md "Read the CLI and MCP guide in English") | [명령 사용 안내](../../docs/guides/stellar-cli.ko.md "Read the CLI and MCP guide in Korean") |
| Generated code and crate map | [Developer guides](../../docs/guides/README.md "Browse developer guides in English") | [개발 가이드](../../docs/guides/README.ko.md "Browse developer guides in Korean") |
| Plugin development | [Plugin SDK](../../sdk/plugin/README.md "Read the plugin SDK guide in English") · [Plugin examples](../../examples/plugins/README.md "Explore plugin examples in English") | [플러그인 SDK](../../sdk/plugin/README.ko.md "Read the plugin SDK guide in Korean") · [플러그인 예제](../../examples/plugins/README.ko.md "Explore plugin examples in Korean") |

Engineering records in Korean include the [implementation and verification plan](../../docs/PROJECT_STELLAR_IMPLEMENTATION_PLAN.md "Review implementation tasks and verification requirements"), [architecture decisions](../../docs/adr/ "Find recorded architecture decisions"), [internal specifications](../../docs/spec/ "Browse internal format specifications"), [engineering policies](../../docs/architecture/ "Review engineering policies") and [measurements](../../docs/status/ "Review repository measurements and baselines"). The [task ledger](../../planning/task-status.yaml "Inspect the status recorded for each task") is generated with `cargo xtask generate-ledger`.

<a id="scripts"></a>

## 🛠️ Scripts

| Command | Purpose |
| --- | --- |
| `./scripts/readme_update.sh` | Generate both READMEs and the shared hero from the presets in `assets/docs/`. |
| `./scripts/source_inventory.sh` | Count tracked, generated and vendored files in `docs/status/source-inventory.md`. |
| `./scripts/macos/smoke.sh` | Build the Debug app and check FFI, lifecycle, command installation and updates. |
| `./scripts/macos/release_build.sh` | Build the unsigned arm64 Release app and check its configuration and structure. |
| `./scripts/macos/bundle_check.sh` | Check the bundle structure, links, rpaths and signatures, then launch a relocated copy. |
| `./scripts/macos/codesign_bundle.sh` | Sign nested code and the app using the hardened runtime. |
| `./scripts/macos/sign_release.sh` | Build, sign and verify a release with Developer ID or Apple Development (`--development`). |
| `./scripts/macos/notarize.sh` | Notarize a Developer ID build, staple the ticket and check Gatekeeper assessment. |
| `./scripts/ci/check-commit-subjects.sh` | Check commit subjects after the baseline revision. |
| `./scripts/ci/check-adr-policy.sh` | Check changed paths against the architecture decision policy. |
| `cargo xtask <command>` | Run repository tools. See `cargo xtask help` for the list. |

<a id="repository-structure"></a>

## 🗂️ Repository structure

```plaintext
project-stellar
├── .cargo/                 # Cargo aliases, including cargo xtask
├── .githooks/              # Local Git hooks
├── .github/                # Pull request template and workflows
├── apps/                   # Native shell, currently macOS with AppKit and Swift
├── assets/                 # README presets, hero and app icons
├── benchmarks/             # Performance fixtures
├── config/                 # Dependencies, versions, budgets and verification policies
├── crates/                 # Shared Rust core
├── docs/                   # Product design, architecture, plans and evidence
├── examples/               # Example plugins
├── planning/               # Generated task ledger
├── scripts/                # Documentation, CI and macOS build tools
├── sdk/                    # Plugin SDK
├── skills/                 # Design guide for external agents
├── tests/                  # Cross-crate integration tests
├── tools/                  # xtask, stellar and MCP bridge
├── .gitattributes          # File attributes and line endings
├── .gitignore              # Untracked build and local files
├── AGENTS.md               # Repository instructions
├── CLAUDE.md               # Symlink to AGENTS.md
├── Cargo.lock              # Dependency lockfile
├── Cargo.toml              # Rust workspace
├── README.md               # Generated English overview
├── README.ko.md            # Generated Korean overview
└── rust-toolchain.toml     # Pinned Rust toolchain
```
