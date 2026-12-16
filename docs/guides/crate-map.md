# Workspace crate map

**English** · [한국어](crate-map.ko.md "Read this guide in Korean")

This guide follows the workspace members in the root `Cargo.toml`, each crate's manifest and module
declarations, and the dependency policy in `tools/xtask/src/crate_graph.rs`. If the guide and code
disagree, follow the code.

## Contents

- [Reading the map](#reading-the-map "Understand dependency conventions")
- [Dependency summary](#dependency-summary "Compare allowed and declared dependencies")
- [Shared foundations](#shared-foundations "Explore shared types and diagnostics")
- [Document model and editing](#document-model-and-editing "Review document types, commands and history")
- [Layout, text, scenes and rendering](#layout-text-scenes-and-rendering "Follow layout, shaping and rendering")
- [Storage, projects and Git](#storage-projects-and-git "Explore storage, project files and Git integration")
- [App runtime and shell boundaries](#app-runtime-and-shell-boundaries "Check runtime, FFI and shell responsibilities")
- [Agent tools](#agent-tools "Review CLI, MCP and local communications")
- [Target Profiles and accessibility](#target-profiles-and-accessibility "Explore target capabilities and accessibility semantics")
- [Development tools](#development-tools "Find tools for verification and benchmarks")
- [Related documents](#related-documents "Find supporting architecture and planning documents")

## Reading the map

- **Names.** All package names except `xtask` use the `stellar-` prefix. Tables and dependency lists
  here omit the prefix. Rust code uses underscores, as in `stellar_core_types`.
- **Allowed direct dependencies** come from `allowed_edges()` in `crate_graph.rs`. The command
  `cargo xtask validate-crate-graph` compares this list against dependencies with the `stellar-` prefix
  in all dependency tables (`[dependencies]`, `[build-dependencies]`, `[dev-dependencies]` and
  `[target.<spec>.*]`) of the `crates/*` and `tools/stellar-*` manifests. Packages outside the policy fail
  with `unknown-crate` and unlisted edges fail with `forbidden-edge`.
- **Actual dependencies** are the internal dependencies currently declared in manifests. They form a
  subset of the allowed list. Some allowed edges are not yet in use.
- **Forbidden transitive dependencies.** `FORBIDDEN_REACH` in `tools/xtask/src/crate_graph/reach.rs`
  encodes the column in [ADR-0005 §8 · Crate boundaries](../adr/ADR-0005-agent-tool-layers.md#8-crate-배치 "Architecture decision — Crate boundaries") that forbids even transitive reachability. Traversal starts from all
  dependency tables in the source crate, including dev dependencies. Subsequent steps follow only normal
  and build dependencies. The rules currently cover `stellar-cli`, `stellar-ops`, `stellar-local-ipc`,
  `stellar-mcp-core` and `stellar-mcp` in the workspace. Rules for `stellar-agent-protocol` and
  `stellar-agent-host` apply as soon as those crates join the workspace.
- **Outside the graph check.** The graph check and policy table exclude `tools/xtask` (its directory
  name lacks the `stellar-` prefix), `benchmarks/fixtures` and `tests/integration`.
- **External dependencies.** The allowlist is in `config/dependencies.yaml`. The command
  `cargo xtask validate-dependencies` checks every workspace member's direct external dependencies
  ([ADR-0020, decision 5 · Agent dependency checks](../adr/ADR-0020-agent-tool-dependencies.md#decision "Architecture decision — Agent dependency checks")). Manifests pin approved external crates to exact versions with `=`.
- **Shared settings.** All members except `xtask` inherit `edition = "2021"` and `rust-version = "1.96.0"`
  from the workspace (the [ADR-0001 · Rust toolchain](../adr/ADR-0001-rust-toolchain.md "Architecture decision — Rust toolchain") baseline). The `xtask` manifest sets `edition = "2021"` directly
  and omits `rust-version`. All members use `[lints] workspace = true` to apply workspace lints.

## Dependency summary

“dev” denotes a dependency listed only in `[dev-dependencies]`. The marker `[test-support]` indicates that
the dependency has this feature enabled.

| Crate | Location | Allowed direct dependencies (policy) | Actual internal dependencies | Direct external dependencies |
|---|---|---|---|---|
| core-types | `crates/core-types` | None | None | None |
| diagnostics | `crates/diagnostics` | core-types | core-types | None |
| expressions | `crates/expressions` | core-types | core-types | None |
| document | `crates/document` | core-types, expressions | core-types, expressions | None |
| commands | `crates/commands` | document, core-types | core-types, document. dev — document`[test-support]` | None |
| history | `crates/history` | commands, core-types | commands, core-types. dev — commands`[test-support]` | None |
| bindings | `crates/bindings` | core-types, expressions | core-types, expressions | None |
| layout | `crates/layout` | core-types | core-types | None |
| text | `crates/text` | core-types | core-types | `harfrust =0.15.0`, `unicode-bidi =0.3.18`, `unicode-segmentation =1.13.3`, `unicode-linebreak =0.1.5` |
| scene | `crates/scene` | core-types | core-types | None |
| renderer-core | `crates/renderer-core` | scene | scene | None |
| renderer-metal | `crates/renderer-metal` | renderer-core | renderer-core | None |
| renderer-d3d12 | `crates/renderer-d3d12` | renderer-core | renderer-core | None |
| export | `crates/export` | core-types, scene | core-types, scene | None |
| codegen | `crates/codegen` | core-types, target-profile, accessibility, layout | core-types, target-profile, accessibility, layout | None |
| storage | `crates/storage` | core-types | core-types | None |
| assets | `crates/assets` | storage, core-types | core-types, storage | None |
| dependencies | `crates/dependencies` | core-types | core-types | None |
| git-porcelain | `crates/git-porcelain` | core-types | core-types | None |
| project | `crates/project` | core-types, document, storage, assets, dependencies, git-porcelain, commands, history, text | core-types, document, storage, assets, dependencies, git-porcelain, commands, history, text. dev — document`[test-support]` | `yaml-rust2 =0.11.0` |
| semantic-diff | `crates/semantic-diff` | document, core-types | document, core-types. dev — document`[test-support]` | None |
| semantic-merge | `crates/semantic-merge` | semantic-diff | semantic-diff | None |
| runtime | `crates/runtime` | core-types, document, commands, history, project, storage, assets, renderer-core, scene, text, ops, git-porcelain | core-types, document, commands, history, project, storage, renderer-core, scene, text, ops, git-porcelain. dev — assets, document, ops, git-porcelain, text`[test-support]` | None |
| ffi | `crates/ffi` | core-types, runtime | core-types, runtime | None |
| terminal | `crates/terminal` | core-types | core-types | None |
| local-ipc | `crates/local-ipc` | core-types | None | None |
| ops | `crates/ops` | project, document, commands, history, storage, semantic-diff, semantic-merge, diagnostics, codegen, accessibility, target-profile | project, document, commands, storage, semantic-diff, semantic-merge, codegen, accessibility, target-profile. dev — document`[test-support]` | None |
| cli | `tools/stellar-cli` | ops, diagnostics | ops. dev — ops`[test-support]` | None |
| mcp-core | `crates/mcp-core` | ops, agent-protocol, local-ipc, diagnostics | ops, local-ipc. dev — ops`[test-support]` | None |
| mcp | `tools/stellar-mcp` | mcp-core, core-types, diagnostics, local-ipc | mcp-core, local-ipc. dev — mcp-core`[test-support]` | None |
| target-profile | `crates/target-profile` | core-types | core-types | None |
| accessibility | `crates/accessibility` | core-types | core-types | None |
| `xtask` | `tools/xtask` | Outside policy | storage, core-types | `yaml-rust2 =0.11.0` |
| bench-fixtures | `benchmarks/fixtures` | Outside policy | core-types, document, expressions, storage, project, layout, assets | None |
| integration-tests | `tests/integration` | Outside policy | dev only — core-types, document`[test-support]`, commands`[test-support]`, history, storage, project, git-porcelain`[test-support]`, semantic-diff, semantic-merge, expressions`[test-support]`, renderer-core`[test-support]`, target-profile | None |

The `test-support` feature exposes test fixtures. The commands and ops crates forward the feature from
document, and mcp-core forwards it from ops. CLI and MCP integration tests enable it on dev dependencies.

## Shared foundations

### stellar-core-types

`crates/core-types` provides the foundational types shared by product crates. Its main modules cover stable
and runtime identifiers (`ids`), structured errors (`error`), PropertyKey and PropertyPath (`property`),
strongly typed and unresolved references (`reference`), typed values and geometry (`value`), the `TypedValue`
tagged union (`typed_value`), string values and normalization boundaries (`text`), colors and color spaces
(`color`), gradients (`gradient`), shadows (`shadow`), child ordering keys (`order_key`) and their merge
fixtures (`order_key_merge_fixtures`), the monotonic clock abstraction (`clock`) and the revision newtype
(`revision`). This crate sits at the bottom of the graph. It has no dependencies and the policy allows none.
Key decisions cover [ADR-0007 · Identifiers and references](../adr/ADR-0007-core-types-identifiers.md "Architecture decision — Identifiers and references"),
[ADR-0008 · Values and geometry](../adr/ADR-0008-core-types-values.md "Architecture decision — Values and geometry"), [ADR-0002 · Color conversion tolerances](../adr/ADR-0002-color-transfer-tolerance.md "Architecture decision — Color conversion tolerances") and [ADR-0003 · OrderKey algorithm](../adr/ADR-0003-order-key.md "Architecture decision — OrderKey algorithm").

### stellar-diagnostics

`crates/diagnostics` defines types for structured logs and diagnostic events. Only `Sensitive` holds sensitive
data such as project contents, text and paths. The nonsensitive `TelemetryEvent` accepts only compile-time
constant names (`&'static str`) and numeric codes. Passing sensitive values fails at compile time, as
verified by a `compile_fail` doctest. `SensitiveDiagnostic` separates the nonsensitive event from its
sensitive details. The `memory` module provides CPU and GPU memory budget providers and normalized
buckets. The OS memory provider supports only macOS ([ADR-0006 · Windows deferral](../adr/ADR-0006-windows-support-deferred.md "Architecture decision — Windows deferral")). The only allowed and actual direct
dependency is core-types.

## Document model and editing

### stellar-expressions

`crates/expressions` contains the expression type system and evaluator. The main modules cover types and
nullable `Optional<T>` (`types`), type rules (`rules`, `arithmetic`, `logic`), a registry of function signatures
(`functions`), a closed set of operations (`ops`), the AST and structural validation (`ast`), binary and
canonical serialization (`codec`), cycle detection (`cycle`) and type checking (`typecheck`). GUI editing
uses a projection of blocks and edges (`graph_view`), socket types (`sockets`), edit command plans
(`edit_plan`) and error mapping to blocks and sockets (`gui_diagnostics`). Evaluation spans shared
semantics (`eval`), the bytecode compiler (`bytecode`) and evaluator (`vm`), the AST evaluator (`ast_eval`),
the function evaluator (`function_eval`) and the environment input key registry (`environment`).
The `test_support` module builds only for unit tests or with the `test-support` feature, which is off by
default. For comparison in integration tests, it re-exports Display P3 ↔ sRGB matrices maintained
independently of renderer-core. The only allowed and actual direct dependency is core-types. [ADR-0026 · Bindings and environment keys](../adr/ADR-0026-binding-storage-and-environment-registry.md "Architecture decision — Bindings and environment keys")
defines the environment input key registry and `os_version` encoding.

### stellar-document

`crates/document` owns the document model. It stores data in a generational arena (`arena`) and common
node fields in a structure of arrays (`node_columns`). The `snapshot` module provides the document owner
and a read-only snapshot view. The model covers document, page and View definitions (`definitions`),
node kinds (`node_kind`), validation of parent-child insertions and moves (`tree_ops`), a reference
index (`reference_index`) and hooks for node counts and depth (`tree_stats`). Node payloads include
`frame`, `fragment`, `shape`, `path`, `text` and `image`. The crate also provides the modifier stack
(`modifier`), capability validation (`capabilities`), component definitions, instances and slots
(`component`), Frame control contracts (`control`) and View variables and Variants (`view_variant`).
Registries cover Frame property metadata (`frame_metadata`) and modifier property metadata and
invalidation classes (`modifier_metadata`). The crate contains persistent records (`records`), full
validation (`validate`), canonical encoding and View subtree splitting (`record_codec`), the runtime
document model (`model`), the open document set and its limits (`open_set`, `open_limits`).
The `test_support` module compiles only with the opt-in `test-support` feature or for this crate's unit
tests. Both the policy and manifest list core-types and expressions as direct dependencies. As the
manifest comments explain, expressions handles typed expression sites such as property defaults,
initial values of state variables and transition conditions.

### stellar-commands

`crates/commands` defines the editing command model. According to its module documentation, edits by
users, the system, migrations and future agents all follow the same command path. Its foundations are
command identifiers and provenance (`id`), a numeric registry (`kind`), a serializable closed enum with
validate, apply and invert interfaces (`command`), the application context (`edit`), canonical
serialization (`codec`), target state (`state`), requests with base revisions and preconditions
(`request`), resulting change sets (`change`), revert guards (`guard`) and `CommandTransaction`
(`transaction`), which either succeeds in full or rolls back in full. Specific commands cover node
structure (`node_ops`), `SetProperty` (`property`), modifier stacks (`modifier_ops`), node kind
conversion (`convert`), `DuplicateSubtree` (`duplicate`) and per-window selection (`selection`).
The re-export `pub use stellar_document as document` lets history use document model types without a
direct dependency on document. The `test-support` feature exposes test generators (`test_support`) and
fuzz targets (`fuzz`, `sequence_fuzz`) to tests in other crates. Both the policy and manifest list
document and core-types as direct dependencies.

### stellar-history

`crates/history` manages undo and redo history per window. Its module documentation specifies that
history edits the document exclusively through command transactions. History tracks editing events
for the current session separately from Git history and saved files. The main modules cover history
entries (`entry`), the stack for a single window (`history`), grouping policy (`grouping`) and
per-window history (`window`). Roadmap task [XXV.1 · Persistent history journal](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxv1-영속-history-journal "Implementation plan — Persistent history journal") added the persistent history journal schema
(`journal`), storage location and writes (`journal_store`), restoration after app restart and journal
sealing (`journal_restore`). Both the policy and manifest list commands and core-types as direct dependencies.

### stellar-bindings

`crates/bindings` contains tokens and the unified Binding Graph. Token modules cover definitions, names,
types and TokenSet (`token`), a registry of project, library and document scopes (`registry`), the
dependency graph and cycle rejection before saving (`token_graph`), the value evaluation cache
(`token_cache`) and commands to create, delete, rename and change expressions (`token_commands`).
Binding modules cover Value Binding definitions, serialization and type validation (`binding`), a
dependency graph for tokens, properties, Component Properties and environment inputs (`graph`), a
scheduler that reevaluates only affected bindings in topological order (`scheduler`), provenance of
evaluated values (`provenance`), binding commands (`binding_commands`), a reverse index of environment
inputs (`environment_index`), validation, fallback and reconnection for orphaned bindings (`orphan`,
`fallback`, `orphan_commands`) and a large synthetic graph generator (`synthetic`). Both the policy and
manifest list core-types and expressions as direct dependencies.

## Layout, text, scenes and rendering

### stellar-layout

`crates/layout` is the deterministic layout engine. Its foundations are the input tree (`input`),
output boxes (`output`), coordinates and sizes (`geometry`), the input property and dirty class registry
(`property`), layout revisions (`revision`), errors (`error`) and the entry point (`engine`). It implements
free placement (`free`), Stack layout (`stack`) with grow, shrink and basis (`flex`), Grid layout
(`grid` and the internal `grid_tracks`), Overlay (`overlay`), anchors and constraints (`constraint`)
and local transforms (`transform`). Additional modules handle sizing (`sizing`), hooks for measuring
intrinsic content size (`intrinsic`), the measurement cache (`measure`), per-node input hashes and
output caching (`cache`), rounding policy and logical subpixel units (`rounding`), worker result guards
(`guard`) and a corpus of conformance fixtures (`corpus`). For incremental layout, `dirty` turns
command invalidations into a layout dirty set, `incremental` recomputes layout only in affected regions
and `bench` benchmarks changes to a single leaf. The layout tree view (`view`) flattens Fragments from
the source document. Internal modules read and write canonical bytes (`codec`) and distribute space
(`distribute`). The engine takes its own input tree and has no dependency on document. Its only allowed
and actual direct dependency is core-types.

### stellar-text

`crates/text` is the deterministic text engine. Its modules cover font sources, hashes and face
references (`font`), face registration and deduplication (`registry`), explicit fallback chains
(`fallback`), missing font diagnostics (`missing_font`), a shaping wrapper (`shaping`), bidirectional
text (`bidi`), itemization by script, language and direction (`itemize`), line break opportunities
(`line_break`), font fallback per grapheme (`font_runs`), fixed-point units (`units`), the paragraph
pipeline (`paragraph`), line breaking (`line_layout`), line height and alignment (`text_layout`),
caret placement, selection and hit testing (`caret`), cache keys (`cache`) and incremental paragraph
layout (`incremental`). Internal modules count operations in test builds (`op_count`) and check
alignment invariants in debug builds (`tiling`). The crate forbids unsafe code with
`#![forbid(unsafe_code)]`. Its only allowed and actual internal dependency is core-types. Its only
external dependencies are the pure Rust shaping and Unicode crates approved by [ADR-0016 · Text shaping dependencies](../adr/ADR-0016-text-shaping-dependencies.md "Architecture decision — Text shaping dependencies") (`harfrust`,
`unicode-bidi`, `unicode-segmentation` and `unicode-linebreak`).

### stellar-scene

`crates/scene` provides the immutable Scene model. Its module documentation specifies that the scene
contains copies of values evaluated by the document layer. It holds no Document Nodes or GPU objects
and refers to data resolved by external caches only through `SceneResourceRef` identifiers.
Key modules cover path geometry (`geometry`), a persistent vector with structural sharing (`persistent`),
nodes and resource references (`node`), clip and paint stacks (`stack`), immutable snapshots
(`snapshot`), canonical serialization (`codec`), mapping DocumentRevision to SceneRevision (`revision`),
a read-only handle for the render thread (`handle`), stale snapshot detection (`freshness`), builders
per node kind (`builder`), bounds, spatial indexing, visibility candidates and broad-phase hit testing
(`bounds`, `spatial`, `visibility`, `hit_test`), narrow-phase hit testing per node kind (`narrow_phase`)
and a transient hit-test layer for selection handles and modifier control points (`transient`).
Since renderer-core depends directly only on scene, scene re-exports basic types from core-types such as
`ColorSpace`, `FiniteF32`, `NonFiniteError`, `Size2` and `Vec2`. Its only allowed and actual direct
dependency is core-types.

### stellar-renderer-core

`crates/renderer-core` abstracts rendering across platforms without dependencies back to platform
backends. It provides a backend-independent Render Graph (`render_graph`), the GPU backend interface
(`backend`), generational GPU handles (`gpu_handle`), an upload queue and frame-local allocator
(`frame_resources`), and a frame scheduler that limits the present queue depth to 1 (`frame_scheduler`).
Other modules cover the compiler that splits scene primitives into passes (`pass_compiler`), clip
planning (`clip_plan`), offscreen boundary analysis (`offscreen`), batching (`batching`), compilation
traces (`graph_trace`), a tessellation interface (`tessellation`), stroke tessellation (`stroke`), a
tessellation worker pool that discards stale results (`tessellation_worker`), a glyph atlas interface
(`glyph`), content-based texture cache keys (`texture_cache`), mipmap generation and upload tasks
(`mipmap`), a worker-only image decoder interface (`image_decode`), asset placeholders (`placeholder`)
and thread role markers (`thread_role`). The crate also tracks present queue depth and dropped stale
frames for benchmarks (`present_metrics`) and handles surface output color space negotiation, gamut
warnings and unsupported HDR status (`output_color`). The internal `digest` module computes a
deterministic digest. The `test_support` module builds only for unit tests or with the opt-in
`test-support` feature. For comparison in integration tests, it re-exports the Display P3 ↔ sRGB
matrices maintained independently of expressions. The only allowed and actual direct dependency is
scene. The runtime crate binds these thread role markers to runtime threads ([ADR-0013 · Runtime threads](../adr/ADR-0013-app-runtime-crate.md "Architecture decision — Runtime threads")).

### stellar-renderer-metal

`crates/renderer-metal` provides the Metal backend on macOS. It is gated by `#![cfg(target_os = "macos")]`.
`MetalBackend` implements the `RendererBackend` interface from renderer-core using Metal. The shared layer
passes only handles, descriptors and graphs. Metal objects stay inside the crate. Without external binding
crates, it directly declares the Objective-C runtime (`objc_msgSend`) and C functions from Metal, QuartzCore
and CoreGraphics (`objc`, `sys`). All modules are internal. They handle format mapping (`format`),
`MTLDevice` and the command queue (`device`), CAMetalLayer attachment, drawables, resizing and skipped
frames (`surface`), texture creation (`texture`), buffers and uploads (`buffer`), shader sources and ABI
(`shaders`), the shader library and pipeline cache (`pipeline`), draw command recording (`commands`),
the transient texture pool (`transient`), RenderGraph pass encoding (`encode`), per-frame CPU timestamp
traces (`trace`), GPU timestamp queries (`timestamps`), error events and GPU memory budgets (`events`)
and the backend implementation (`backend`). The public API exposes `MetalBackend` (accepting the shell's
CAMetalLayer through `with_layer` or drawing only to external textures through `headless`), `MemoryUsage`,
`MetalEvent`, `ShaderError`, `LayerOptions`, `SurfaceStats`, `MetalFrameTrace`, timing constants and the
backend identifier `BACKEND = "metal"`. Tests [XI.8.1 · Metal initialization](../task-reports/XI.8.1.md "Task report — Metal initialization")–[XI.8.7 · Metal error handling](../task-reports/XI.8.7.md "Task report — Metal error handling") run on a real Metal device. A missing device
fails the tests unless `STELLAR_ALLOW_MISSING_METAL=1` explicitly allows skipping them. The only allowed
and actual direct dependency is renderer-core. There are no external dependencies. The target platform
is macOS under [ADR-0006 · Windows deferral](../adr/ADR-0006-windows-support-deferred.md "Architecture decision — Windows deferral").

### stellar-renderer-d3d12

`crates/renderer-d3d12` is the skeleton of a Windows Direct3D 12 backend, gated by
`#![cfg(target_os = "windows")]`. It contains only the constant `BACKEND = "d3d12"`. [ADR-0006 · Windows deferral](../adr/ADR-0006-windows-support-deferred.md "Architecture decision — Windows deferral") defers
Windows support while keeping this skeleton in a state that builds and passes tests. Its only allowed
and actual direct dependency is renderer-core.

### stellar-export

`crates/export` is the roadmap crate for PNG and SVG export ([Phase XX · PNG and SVG export](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xx-로드맵--pngsvg-내보내기 "Implementation plan — PNG and SVG export")). It takes an immutable Scene
Snapshot as input and has no direct access to the document model or GPU objects. Its current modules
cover export requests and field schemas (`request`), pinning the input scene snapshot and resource
revisions (`capture`) and SVG vector conversion (`svg`). Both the policy and manifest list core-types
and scene as direct dependencies. [ADR-0019 · Roadmap and benchmark crates](../adr/ADR-0019-roadmap-crates.md "Architecture decision — Roadmap and benchmark crates") introduced this roadmap crate.

### stellar-codegen

`crates/codegen` is the roadmap crate for one-way platform code generation ([Phase XXII · Platform code generation](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxii-로드맵--단방향-플랫폼-코드-생성 "Implementation plan — Platform code generation")). It has no direct
access to the document model or binding graph. Its inputs are the local models from lower-level crates
(`ViewModel` from target-profile, `LayoutInput` from layout and `AccessibilitySnapshot` from accessibility)
alongside state variable and token declarations. It resolves them for a single Target Profile to produce
a neutral intermediate representation (`ir::CodegenIr`). Its current modules cover the IR and semantic
snapshot (`ir`), deterministic text helpers (`text`), the adapter note facet (`facet`), the Web adapter's
HTML model, accessibility mapping and static accessibility checks (`web`), and the Apple adapter's Swift
output for accessibility and color spaces (`apple`).
There is no API to read generated code back in. Both the policy and manifest list core-types,
target-profile, accessibility and layout as direct dependencies. [ADR-0049 · Code generation inputs](../adr/ADR-0049-codegen-crate.md "Architecture decision — Code generation inputs") defines the crate and its
input boundaries.

## Storage, projects and Git

### stellar-storage

`crates/storage` implements generation-based storage. Its modules cover canonical binary encoding
(`canonical`), content hashing (`hash`), the chunk store (`chunk`), atomic file writes (`atomic_file`),
generation storage (`generation`), save transactions (`save`), garbage collection (`gc`), and schema
versions and migrations (`migration`). The internal `fs_guard` limits reads to regular files within
size limits, rejects symlinks as storage directories and compares file identities. The only permitted
direct dependency is core-types, which the crate uses. Key decisions cover the content hash algorithm
([ADR-0004 · Content hashing](../adr/ADR-0004-content-hash.md "Architecture decision — Content hashing")), the storage format baseline ([ADR-0010 · Storage format](../adr/ADR-0010-storage-format-baseline.md "Architecture decision — Storage format")), save transactions, GC retention and migrations
([ADR-0011 · Save, cleanup and migration](../adr/ADR-0011-storage-save-gc-migration.md "Architecture decision — Save, cleanup and migration")), chunk split thresholds ([ADR-0012 · Chunk split thresholds](../adr/ADR-0012-chunk-split-threshold.md "Architecture decision — Chunk split thresholds")) and hardening of the decoder and file access ([ADR-0015 · Decoder hardening](../adr/ADR-0015-storage-hardening.md "Architecture decision — Decoder hardening")).

### stellar-assets

`crates/assets` provides content-addressed asset storage. It includes identifiers (`id`), media types
(`media_type`), records and canonical encoding (`record`), fingerprints of external sources using HMAC
with a per-device secret key (`origin`), streaming content hashes (`hash_stream`), content file paths
(`path`), the store, external file imports and deduplication (`store`), the catalog (`catalog`), writes
using a temporary file, fsync and atomic rename (`atomic_write`), reimporting sources (`update_source`),
path boundaries for in-project sources (`project_source`), asset content garbage collection (`gc`) and
import policy (`policy`). The internal `fs_guard` opens files without following symlinks and compares
file identities. The permitted and actual direct dependencies are storage and core-types. Content
hashing follows [ADR-0004 · Content hashing](../adr/ADR-0004-content-hash.md "Architecture decision — Content hashing").

### stellar-dependencies

`crates/dependencies` models dependencies on external Git-based component and token libraries ([Phase XV · External libraries](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xv-git-기반-외부-componenttoken-library "Implementation plan — External libraries")).
The project crate implements the traits and connects the format-neutral tree (`node`) to the
`stellar.yaml` and `stellar.lock.yaml` text formats, system Git, project probing and storage validation.

The main modules cover declarations (`declaration`), version selectors and lockfile pins (`selection`),
conflicting declarations (`validation`), sensitive value classification and redaction (`sensitivity`),
the dependency graph and transitive resolution (`graph`, `resolver`), system Git execution and ref
resolution (`git`, `git_refs`), library caching (`content_hash`, `cache_root`, `cache_index`, `mirror`,
`cache_entry`, `cache_lock`, `entry_validation`, `cache_privacy`), lockfile conversion and integrity
(`lock`, `lock_integrity`), local path overrides (`local_override`) and warnings about multiple versions
(`duplicate_report`).

For projects consuming a library (Phases [XV.5 · Read-only library loading](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xv5-읽기-전용-library-로드 "Implementation plan — Read-only library loading") and [XV.7 · Library updates](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xv7-library-업데이트 "Implementation plan — Library updates")), the crate provides read-only library snapshots
and resource keys (`library_snapshot`), external component and token references (`external_ref`),
read-only policies for library resources (`read_only`), scope resolution for external references
(`ref_resolution`), loading libraries from the lockfile and opening projects partially (`library_load`),
preparing update candidates (`library_update`) and semantic diffs of library resources (`resource_diff`).

The only permitted and actual direct dependency is core-types. The document and commands crates
cannot depend on this crate, so the project crate or the runtime working through project must connect
the `read_only` decision to command handling. This connection is still pending. Key decisions cover the
common format for dependency and lockfile entries ([ADR-0021 · Manifest and lock entries](../adr/ADR-0021-dependency-manifest-lock-format.md "Architecture decision — Manifest and lock entries")), library cache entry scope and content
hashing ([ADR-0022 · Library cache hashing](../adr/ADR-0022-library-cache-entry-content-hash.md "Architecture decision — Library cache hashing")) and library snapshot resource keys ([ADR-0027 · Library resource keys](../adr/ADR-0027-library-snapshot-resource-key.md "Architecture decision — Library resource keys")).

### stellar-git-porcelain

`crates/git-porcelain` implements porcelain for system Git. It leaves documents untouched and exposes Git
state only through snapshots for each `SnapshotSource` (file lists, blobs and temporary project directories
materialized on disk). The Git execution layer covers executable discovery (`discovery`), version probing
(`version`), secure command execution (`runner`), cancellation and process tree termination (`cancel`),
command results, output decoding and trace redaction (`command`, `decode`, `trace`). Installation support
includes a state machine (`install_state`), macOS and Windows adapters (`install_macos`, `install_windows`)
and detection after installation (`reprobe`).

Repository operations include `repo`, `ops`, `status`, `repo_status`, `classify`, per-file status by area
(`file_status`), separate handling of failures in raw and semantic status (`project_status`), a temporary
tree writer for staging candidates (`candidate_tree`), `commit`, `identity`, `object`, `remote`, `refname`,
the trust gate (`trust`), location detection (`location`), capability probing (`capability`), conflict
collection and virtual snapshots (`conflict`, `conflict_snapshot`), the snapshot provider (`snapshot`)
and Git LFS detection (`lfs`). Roadmap features include advanced Git core APIs (`advanced`) and Merge
Composer (`composer`).

The `fixture` module provides a Git integration fixture harness behind the `test-support` feature.
The `corpus` module, available only in Unix test builds, supplies a Git corpus with unusual paths,
file modes, LFS pointers and corrupt projects. The only permitted and actual direct dependency is
core-types. [ADR-0006 · Windows deferral](../adr/ADR-0006-windows-support-deferred.md "Architecture decision — Windows deferral") retains the Windows installation adapter as Windows-specific code.

### stellar-project

`crates/project` manages the project lifecycle and ties together more core crates than any other crate.
File format modules cover restricted YAML (`yaml`), the `stellar.yaml` manifest (`manifest`), conversion
to and from the format-neutral dependency tree (`manifest_node`), reading library manifests at an exact
commit (`manifest_source`) and the `stellar.lock.yaml` model and write transaction (`lock`, `lockfile_write`).

Lifecycle modules cover folder names, root validation and identity (`folder_name`, `root`, `identity`),
creation and scaffolding (`create`, `fs_transaction`, `scaffold`), probing before opening a project
(`probe`), trust state, trust storage and the capability matrix (`trust`, `trust_store`, `capability`),
clone requests (`clone`), recovery snapshots (`recovery`, `recovery_payload`, `recovery_probe`,
`recovery_shutdown`), path resolution (`path_resolver`), document and chunk model I/O (`document_io`),
file watching and external changes (`watcher`, `external_change`), per-window document sessions and
automatic reload of external generations in windows with no local edits (`window_session`), delayed
autosave (`autosave`), loading saved projects (`saved_project`), private temporary directories
(`private_temp`), opening virtual projects for conflicts (`conflict_open`) and fonts (`fonts`).

The crate uses all nine permitted direct dependencies, core-types, document, storage, assets,
dependencies, git-porcelain, commands, history and text. Commands and history support dirty-state
checks for autosave and window sessions ([XIII.1.2 · Autosave triggers](../task-reports/XIII.1.2.md "Task report — Autosave triggers") and [XIII.3.1 · Automatic reloads](../task-reports/XIII.3.1.md "Task report — Automatic reloads")). The external dependency is
`yaml-rust2 =0.11.0`. The `inspect` subcommand of `stellar` uses this crate's `probe` and `root`.
The key decision is [ADR-0021 · Manifest and lock entries](../adr/ADR-0021-dependency-manifest-lock-format.md "Architecture decision — Manifest and lock entries").

### stellar-semantic-diff

`crates/semantic-diff` implements semantic diff (Phase [XIV.3 · Semantic diffs](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xiv3-semantic-snapshot과-diff-모델 "Implementation plan — Semantic diffs")). It expands persistent records from Git
HEAD, the index and the working tree into a `SemanticSnapshot` indexed by StableId, then compares
two snapshots at the granularity of `StableId + PropertyPath`. Modules cover property values and keys
(`value`, `keys`), snapshot modeling and construction (`snapshot`, `build`), the change model (`change`),
diffing (`diff`), canonical encoding (`codec`) and applying diffs (`apply`).

Modules for the Git UI classify semantic status across HEAD, the index and the working tree (`status`),
plan staging of selected changes (`stage`), track the change dependency graph (`dependency`), validate
snapshot integrity (`validate`) and map snapshots back into persistent document records (`records`).
Since semantic-merge depends only on this crate, it re-exports shared value types through
`pub use stellar_core_types as core_types`. The permitted and actual direct dependencies are document
and core-types.

### stellar-semantic-merge

`crates/semantic-merge` implements three-way semantic merge (Phase [XIV.10 · Three-way merge](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xiv10-3-way-semantic-merge-엔진 "Implementation plan — Three-way merge")). It compares the base, ours
and theirs versions of a `SemanticSnapshot` by `StableId + PropertyPath`, automatically merges disjoint
changes and records overlapping changes as conflicts that retain all three states. Modules cover the
input, result and conflict models (`model`) and the merge engine (`merge`). The only permitted and actual
direct dependency is semantic-diff. A three-way list merge combines page, View and Slot definition lists
and reconciles them with the objects that remain in the candidate ([SM-1 · Page and View merge](../task-reports/XIV.10.6.md#sm-1-해소-2026-11-14 "Resolution — Page and View merge") fix, task report [XIV.10.6 · Independent insertions](../task-reports/XIV.10.6.md "Task report — Independent insertions")).

## App runtime and shell boundaries

### stellar-runtime

`crates/runtime` supplies the app process runtime. It implements the core side of the in-process threading
model in architecture [§9.2 · App threads](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#92-threads-in-the-app-process "Technical architecture — App threads") (Native UI, Document, Render and Worker Pool). Modules include the
DocumentThread event loop (`document_thread`), the bounded command queue from the UI to DocumentThread
and input prioritization (`command_queue`), RenderThread and lock-free handoff of the latest scene
snapshot (`render_thread`), and the app runtime at the shell boundary, including project and document
sessions, completion events and state snapshots (`app`).

Threading and synchronization use only the standard library, with no external dependencies. The native
shell reaches this crate through `stellar-ffi`. There is no reverse dependency on ffi. Per-window editing
and saving use commands, history, project and storage. The viewport uses scene. Validation of Git
candidates for selective staging uses ops and git-porcelain. See the table above for permitted and
actual dependencies. Key decisions cover crate boundaries and threading ([ADR-0013 · Runtime threads](../adr/ADR-0013-app-runtime-crate.md "Architecture decision — Runtime threads")) and the FFI between
the shell and core ([ADR-0014 · Shell and core FFI](../adr/ADR-0014-ffi-shell-surface.md "Architecture decision — Shell and core FFI")).

### stellar-ffi

`crates/ffi` defines the C ABI between the native shell and the core. Runtime handles are integer keys
into a registry, with 0 reserved as invalid. No opaque pointers cross the boundary. All operation functions
return `StellarStatus`, and `stellar_last_error` retrieves error details for each handle without global
error state. Every boundary uses `ffi_guard` to convert panics into `InternalPanic` before they cross it.
Project and document requests (`stellar_project_*`, `stellar_document_*`) go to `AppRuntime` in
`stellar-runtime`. The shell receives completion information only by pulling events and state snapshots.

Input modules cover shared input events (`input`), the macOS `NSEvent` adapter (`input_macos`) and a
coalescing input queue (`input_queue`, capacity `INPUT_QUEUE_CAPACITY` = 4096). The crate builds with
`crate-type = ["lib", "staticlib"]`. The command `cargo xtask generate-ffi-header` generates the C header
`crates/ffi/include/stellar_ffi.h`. The permitted and actual direct dependencies are core-types and runtime.
The crate accesses document and project operations exclusively through runtime. Key decisions include
the C ABI baseline in [ADR-0009 · C ABI baseline](../adr/ADR-0009-ffi-c-abi-baseline.md "Architecture decision — C ABI baseline"), [ADR-0013 · Runtime threads](../adr/ADR-0013-app-runtime-crate.md "Architecture decision — Runtime threads") and [ADR-0014 · Shell and core FFI](../adr/ADR-0014-ffi-shell-surface.md "Architecture decision — Shell and core FFI").

### stellar-terminal

`crates/terminal` implements the session core for the integrated terminal ([Phase XVIII · Integrated terminal](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xviii-로드맵--내장-네이티브-pty-터미널 "Implementation plan — Integrated terminal")). It hosts operating
system shells and leaves the UI to the app shell. It does not reimplement Git or AI logic. Modules cover
session identifiers (`id`), profiles containing an argv command array, environment and working directory
(`profile`), the environment variable allowlist (`env`), working directory selection and validation
(`cwd`), child process state (`state`), a per-window registry of multiple sessions (`registry`), a capability
token that restricts launch to trusted projects (`capability`), launch requests and the process boundary
(`launch`), row and column dimensions (`size`), shell settings (`shell`), header metadata (`header`) and a
macOS-only POSIX PTY runner (`pty`).

Session state, output and process state stay in memory and are excluded from saves and recovery snapshots.
Tests enforce the absence of dependencies on storage, project, document and serialization crates. The
only permitted and actual direct dependency is core-types. The key decision is [ADR-0019 · Roadmap and benchmark crates](../adr/ADR-0019-roadmap-crates.md "Architecture decision — Roadmap and benchmark crates").

## Agent tools

### stellar-local-ipc

`crates/local-ipc` provides a local control channel shared by the `stellar-mcp` bridge and the running app
runtime. It uses a Unix domain socket in a per-user private directory and opens no network port. Modules
cover OS user identity and user-specific directories (`os`), the registry of running app endpoints
(`registry`), session nonces (`nonce`), same-user verification and the nonce handshake (`handshake`),
peer credentials (`peer`), code signing identity checks (`code_identity`), authentication criteria
(`auth`), the app endpoint and IPC I/O thread (`listener`) and the lifetime of app-side connections
(`session`). All modules are gated by `cfg(target_os = "macos")`, so the crate builds empty on other
operating systems.

The registry and handshake implementations originally lived in `tools/stellar-mcp` and moved here for
reuse by the app runtime. The policy allows a direct dependency on core-types, but the manifest declares
no internal or external dependencies. The crate must never reach document, commands or ops, even
transitively. Key decisions are in [ADR-0005 §5 · Local authentication](../adr/ADR-0005-agent-tool-layers.md#5-로컬-제어-채널과-신원-확인 "Architecture decision — Local authentication"), [ADR-0005 §8 · Crate boundaries](../adr/ADR-0005-agent-tool-layers.md#8-crate-배치 "Architecture decision — Crate boundaries") and [ADR-0006 · Windows deferral](../adr/ADR-0006-windows-support-deferred.md "Architecture decision — Windows deferral").

### stellar-ops and stellar-cli (the `stellar` command)

`crates/ops` is the L1 library for querying, validating and modifying saved projects. The CLI and MCP
headless read mode share the same snapshot and document query code. The CLI entry point in
`tools/stellar-cli` provides the `stellar` executable, which works without launching the app. See the
[Stellar CLI guide](stellar-cli.md "Read Stellar command examples") for examples. The `query tree` command reads saved nodes in
pages, `export-web` exports fixed Frames in a specified View to HTML and CSS, and `apply` can preview
changes before applying them. Run `stellar --help` for the full command list and usage.

The CLI writes its result envelope to stdout and human-readable diagnostics to stderr. The strict JSON
implementations live in `tools/stellar-cli/src/json.rs` and `crates/mcp-core/src/json.rs`. The
`json_copy_sync` test checks that their bodies are identical. The crate graph blocks dependencies from
L1 to L2 MCP and IPC ([ADR-0005 · Agent tool layers](../adr/ADR-0005-agent-tool-layers.md "Architecture decision — Agent tool layers")).

### stellar-mcp-core and stellar-mcp

`tools/stellar-mcp` is the stdio JSON-RPC entry point. Protocol handling, framing, server logic, app
attachment, headless mode and the resource catalog live in `crates/mcp-core`. The executable reserves
stdout for the protocol and writes logs to stderr. The existing library path re-exports the modules
from mcp-core.

Running without arguments starts a default MCP session. On macOS, `--attach [--instance <id>]`
authenticates and connects to a running app. The option `--connection-info --project <project-path>`
prints headless client registration details for the project. The option
`--headless --project <absolute-path>` restricts the session to a single trusted project root. In this
mode, clients can list resources and templates and read the project structure and document tree.
Document pagination uses a revision and cursor. The list of write tools is empty.
`tools/stellar-mcp/tests/headless_read.rs` checks actual stdio requests and responses
([ADR-0005 · Agent tool layers](../adr/ADR-0005-agent-tool-layers.md "Architecture decision — Agent tool layers"), [XIX.9.3 · Headless reads](../task-reports/XIX.9.3.md "Task report — Headless reads")).

## Target Profiles and accessibility

### stellar-target-profile

`crates/target-profile` implements Target Profiles and the Capability Registry (Phase [IX.10 · Target Profile capabilities](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#ix10-target-profile과-capability-registry "Implementation plan — Target Profile capabilities")). It depends
only on core-types, so the project crate handles conversion between `stellar.yaml` text and a
format-neutral tree (`node`). The document, command and binding layers supply inputs through local
types and traits, such as `ProjectSnapshot` for upgrades and `UpgradeHost` for applying them. Higher-level
crates provide the implementations.

Modules cover the format-neutral manifest tree and schema errors (`node`), profile identifiers, types
and schema versions (`profile`), type-specific fields (`spec`), project profiles and the default profile
(`manifest`), registry versions and the project's pinned version (`registry`), capability states and
registry tables for elements, properties and contracts (`capability`), the built-in registry release
(`builtin`), queries for creation support and reasons for disabling a feature (`query`), environment
inputs to bindings (`environment`), sparse profile override resolution (`overrides`), multi-profile
validation (`validate`), upgrade planning (`upgrade`) and applying and undoing approved upgrades (`apply`).

- The `target_profiles` and `default_target_profile` keys defined by `spec` and `manifest` are drafts
  awaiting integration. They are incompatible with the project crate's parser
  (`docs/spec/stellar-format.md` [§14.5 · Project manifest](../spec/stellar-format.md#145-stellaryaml "File format — Project manifest")), and the crate graph has no project → target-profile edge.
  An ADR still needs to resolve format unification and integration ([IX.10.3 · Default profile](../task-reports/IX.10.3.md "Task report — Default profile") and [IX.10.4 · Version pinning](../task-reports/IX.10.4.md "Task report — Version pinning") `[~]`).
- The crate graph prevents `environment` from using expressions, so it keeps local copies of profile
  keys 1–3 from the [ADR-0026 · Bindings and environment keys](../adr/ADR-0026-binding-storage-and-environment-registry.md "Architecture decision — Bindings and environment keys") environment key registry and the numeric values of the `platform` enum.
  The `constant_copies` integration test compares the two copies.

The only permitted and actual direct dependency is core-types.

### stellar-accessibility

`crates/accessibility` models accessibility semantics independently of the visual layers
(technical architecture [§18 · Accessibility semantics](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#18-accessibility-semantics "Technical architecture — Accessibility semantics"), Phase [IX.8 · Accessibility tree](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#ix8-접근성-의미-트리 "Implementation plan — Accessibility tree")). It identifies sources by StableId, PropertyPath and TypedValue
without reading document or bindings values directly. Modules include canonical binary helpers
(`codec`), accessibility nodes (`node`), an accessibility tree with its own parent and child relationships
(`tree`), a neutral visual source tree for the generator (`source`), the default accessibility tree
generator (`generate`), Control contract mappings for roles, states and actions (`control`), diagnostics
for missing labels, invalid nesting, focus and action mismatches and duplicate reading order entries
(`diagnostics`), and a neutral accessibility snapshot for target adapters (`snapshot`). The
`test_support` module is for unit tests only. The only permitted and actual direct dependency is
core-types.

## Development tools

### xtask

`tools/xtask` runs repository tasks. The alias in `.cargo/config.toml` maps `cargo xtask` to
`cargo run --package xtask --`. The 17 registered commands are `help`, `generate-ledger`,
`generate-ffi-header`, `validate-task-status`, `validate-task-report`, `validate-pr-body`,
`validate-commit-message`, `validate-versions`, `validate-dependencies`, `validate-adr`, `verify-task`,
`sync-plan`, `check-core`, `validate-crate-graph`, `validate-storage-fixtures`, `bench-chunk-size`
and `test-migrations`. Exit codes are 0 for success, 64 for input errors, 65 for policy violations
and 70 for internal errors.

Modules cover dependency direction policy (`crate_graph`), paths protected by ADR policy (`adr_policy`),
dependency approvals (`dependencies`), commit subjects (`commit_message`), PR bodies (`pr_body`),
version checks (`versions`), FFI header generation (`ffi_header`), chunk size measurement (`chunk_bench`),
the migration fixture runner (`migration_fixtures`), storage fixture validation (`storage_fixtures`),
checks for ADR-protected paths and commit subjects against a base commit plus workspace fmt, clippy,
tests and doctests (`check_core`), command dispatch (`commands`), validation of the plan, task tracking
and reports (`plan`, `task_status`, `task_report`, `sync`) and restricted YAML (`yaml`).

As an internal tool, xtask allows `missing_docs` in `main.rs` and sets the edition explicitly to
`"2021"` without inheriting the workspace value. Dependencies include storage and core-types for the
chunk size benchmark harness, plus `yaml-rust2 =0.11.0`. The crate graph policy check excludes xtask.

### stellar-bench-fixtures

`benchmarks/fixtures` generates performance baseline fixtures ([XVI.3 · Benchmark fixtures](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xvi3-기준-프로젝트-fixture "Implementation plan — Benchmark fixtures")). Product code has no dependency
on this development crate. Fixtures are regenerated on demand from the generator version, fixture type,
seed and size parameters. The repository does not store the fixture files. The generator assembles
documents with the actual document model, runs full validation, builds a chunk model using
`stellar_project::document_io` and computes the content hash.

Modules cover large synthetic fixtures (`synthetic`), limit cases (`limits`), workload fixtures
(`workload`), a sparse synthetic asset provider (`asset_provider`), a summary of the chunk split plan
(`split`) and content hashing (`digest`). Shared components include a deterministic PRNG (`rng`),
a StableId allocator (`ids`), generation errors (`error`), the payload factory and document finalization
(`build`) and the generation CLI (`cli`). Run `cargo run -p stellar-bench-fixtures --release -- <fixture>`
to print a JSON summary. Dependencies are core-types, document, expressions, storage, project, layout
and assets. The crate graph policy check excludes this crate. The key decision is [ADR-0019 · Roadmap and benchmark crates](../adr/ADR-0019-roadmap-crates.md "Architecture decision — Roadmap and benchmark crates").

### stellar-integration-tests

`tests/integration` is dedicated to end-to-end scenarios spanning several crates. It follows the
development crate principles in [ADR-0019 · Roadmap and benchmark crates](../adr/ADR-0019-roadmap-crates.md "Architecture decision — Roadmap and benchmark crates"). Product crates have no dependency on it. Tests live under
the crate's `tests/` directory.

- Project scenarios include `project_lifecycle`, `recovery_round_trip`, `chunk_layout`, `component_library`,
  `gesture_grouping`, `multi_window` and `random_sequences`. Shared helpers live in `tests/common/`
  (`mod.rs`, `builders.rs`).
- Git scenarios include `git_snapshot_diff`, `git_semantic_merge` and `git_trust_gate`. Shared helpers
  in `tests/git_common/mod.rs` use the git-porcelain fixture harness.
- The `constant_copies` test checks that crates forbidden from depending on each other by the crate
  graph agree on shared contract values they store separately. It compares target-profile's copy of
  the environment key registry with the original in expressions, and the Display P3 ↔ sRGB matrices
  in expressions and renderer-core.
- One test reproducing a known defect carries `#[ignore]`. It is
  `product_serializer_splits_views_over_approved_threshold` in `chunk_layout` (see remaining risks
  in the [V.6.4 · Chunk split planning](../task-reports/V.6.4.md "Task report — Chunk split planning") report). After the [SM-1 · Page and View merge](../task-reports/XIV.10.6.md#sm-1-해소-2026-11-14 "Resolution — Page and View merge") fix, the regression test
  `independent_page_and_view_insertions_merge_cleanly` in `git_semantic_merge` runs by default.

The `[dependencies]` table is empty. The `[dev-dependencies]` table lists core-types, document
(`test-support`), commands (`test-support`), history, storage, project, git-porcelain (`test-support`),
semantic-diff, semantic-merge, expressions (`test-support`), renderer-core (`test-support`) and
target-profile. The crate graph policy check excludes this crate.

## Related documents

- The [crate dependency graph](../architecture/crate-dependency-graph.md "Check permitted crate dependencies") provides a human-readable reference for permitted direct dependencies.
- [Architecture decision records](../adr/ "Browse the architectural decisions")
- [Technical architecture](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md "Read the technical architecture")
- [Implementation plan](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md "Review implementation tasks and acceptance criteria")
- [Stellar CLI guide](stellar-cli.md "Read the Stellar command reference")
