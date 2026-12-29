# Export a saved View or Frame to HTML and CSS

**English** · [한국어](web-frame-export.ko.md "HTML과 CSS 내보내기 국문 명세")

`stellar export-web` writes a standalone HTML document for one saved state. It supports Frames, Fragments, Rectangles and the component subset below. Text or another unsupported element in the output scope prevents export.

## Input and execution

```sh
stellar query /path/to/project project
stellar export-web /path/to/project DOCUMENT_UUID VIEW_UUID > /tmp/view-result.json
# Extract the page only if the export exited with status 0.
jq -jer '.result.html' /tmp/view-result.json > /tmp/view.html
```

Pass a project directory and explicit document and View IDs. Save edits first. The command cannot see unsaved changes, the active window or the app's current Variant. `ProjectSnapshot` reads the text source when the local cache is missing, unreadable or behind. Otherwise it reads the cached generation. A single View file from `text-source export` is not a project. The document loader validates all its Views, including ones outside the exported subtree.

By default the output starts at `ViewDefinition.root_frame`. Either option can be omitted.

```sh
stellar export-web /path/to/project DOCUMENT_UUID VIEW_UUID --frame FRAME_UUID --variant VARIANT_UUID
```

- `--frame` chooses a saved Frame in the View. It omits ancestor transforms and keeps inherited visibility. For a Frame in a Slot, this includes the Slot host and its ancestors in the component definition. The export records the component source hash even when the selected subtree contains no instances.
- `--variant` applies matching rules for the selected conditions. Context values flow through Bindings. The result contains no runtime transitions or Motion.
- Omitting `--variant` selects the base View.

The `result` object in the `stellar-cli/result` v1 JSON envelope contains `revision`, `document`, `view`, `root_frame`, `variant` (null if omitted), `format` and `html`. The format is `css-layout-html` when an element has a layout record or its active defaults differ from the Web defaults for its kind. Otherwise it is `fixed-free-frame-html`. The page includes a doctype, UTF-8 metadata, viewport and embedded CSS. It needs no external styles, scripts, fonts, assets or network. The caller controls redirection. Export writes no project files or Git state.

A new project's document manifest v2 font table does not affect Frame or Rectangle geometry or color. Text in scope yields a diagnostic with the node ID.

## Supported values

See [CSS properties](../adr/ADR-0024-css-based-design-properties.md "Design property conventions"), [code generation](../adr/ADR-0025-prototyping-context-codegen-direction.md "Prototyping and generation scope") and the [property model](../design/property_model.md "Stored properties"). The source values come from `crates/document/src/frame.rs`, `records.rs`, `fragment.rs` and `crates/core-types/src/color.rs`. CSS longhands express saved values without adding property bundles, Variant keys, layout records or a new document schema.

| Stored input | Output |
|---|---|
| Frame with `layout_mode: None` in fixed Free layout | Relative root and absolutely positioned children |
| Size | Pixel width and height with `box-sizing: border-box` |
| Child translation | Integer offsets in `left` and `top`, minus the nearest Frame parent's border. The matrix holds the fractional translation in that coordinate system. |
| Root translation | Omit canvas placement and preserve the linear transform. |
| Affine transform | `matrix(a, b, c, d, fractionalTx, fractionalTy)` with `transform-origin: 0px 0px`. Both translations are zero at the root. Rotation and scale stay in the matrix. |
| Solid background | `background-color`, transparent when absent |
| Border | Four equal widths and solid styles with per-side colors. If absent, use 0px, none and transparent. |
| Corner radii | Four pixel longhands with CSS overlap normalization |
| `Clipping::Disabled` | Visible overflow on both axes |
| `Clipping::FrameBounds` | Clip both axes at `overflow-clip-margin: border-box` and apply `clip-path: border-box` for rounded corners. |
| `visible: false` | `display: none` and accessibility hiding, inherited through Fragments |
| Fragment | Expand children in place without creating an element or coordinate system. |
| OrderKey | DOM order with `z-index: 0` on each Frame to create a stacking context |
| StableId | The stable ID from `web::aria::element_id` |
| Name and lock | Editing metadata only. Names do not supply Text, buttons, roles or labels. |

### Placed Free Frame components

The project loader validates `design/components/*.stellar.yaml` once per request when needed. Instances share the same in-memory definition. A cached revision identifies its generation. A text revision includes the next generation number and a hash of the cache and source files, including a non-`css` default set selection. When present, `result.component_source_hash` is the SHA-256 of the component file names and bytes. In a project still using legacy storage, changing definitions in Git can alter output without changing the revision.

The outer instance replaces the definition root's translation and applies its active Transforms in order after the linear part. Children retain relative placement, order, borders and clipping. Hiding any ancestor, instance or definition node hides its descendants. The outer DOM ID uses the document instance ID. For a virtual descendant, join each ID in the instance path and the definition node ID with hyphens. Each part starts with `s-` followed by 32 hex digits. This distinguishes repeated nested definitions.

The root must be a placeable Free Frame. Expansion preserves the order of child Frames, Fragments and nested instances. Instance dimensions accept px or auto. Only Transform modifiers may be active on an instance. Valid Slot content appears under its resolved parent in the resolved order. Owned children keep their document IDs and follow the usual Binding, modifier and export rules. Saved parents and order keys remain intact.

The [final value rules](../adr/ADR-0163-node-final-values-and-binding-evaluation-errors.md "Evaluation and errors") apply public Property overrides through the same registry as `SetProperty`. A [component-owned Binding](../adr/ADR-0162-node-binding-persistence.md "Binding persistence") links a definition property to one Property reference. Declarations come from `design/interfaces/` and links from `design/components/`. Overrides must satisfy declaration, exposure, type and direct-access rules. An unapplied override fails the export. Layout inputs of the virtual root, including dimensions used by the instance box, remain restricted. Definition expressions other than Property links are unsupported.

The library loader confines paths to the project and allows 4,096 files totaling at most 64 MiB. Placed component Frames require invertible accumulated transforms. Expansion is capped at 16,384 entries per export, counting pending children in the limit check, with a maximum depth of 256 from root depth 0. The expansion limit does not apply to ordinary document Frames.

### Colors and geometry limits

The output preserves tagged sRGB or Display P3 and straight RGBA. Hex is reserved for sRGB values that round-trip through 8 bits per channel. Other values use `color(srgb ...)` or `color(display-p3 ...)`. Extended channels are neither clamped nor converted to another space. Numbers use the shortest round-trip f32 representation. Browser gamut mapping, rasterization and blending can differ. Partially transparent colors produce a `browser-color-compositing` warning with the node ID.

The reference browser is Chromium at DPR 1 and 100% zoom with support for [CSS Color 4](https://www.w3.org/TR/css-color-4/#color-function "Explicit color spaces"), [overflow clip margins](https://www.w3.org/TR/css-overflow-3/#overflow-clip-margin "Overflow clip edge") and `clip-path: border-box`.

- Dimensions, child offsets and radii must have magnitudes at most 1,000,000px. Dimensions and radii must be nonnegative.
- Linear coefficients are limited to a magnitude of 1024. All four transformed corners must be finite and within ±1,000,000px. The omitted root translation is exempt.
- [Border widths](https://www.w3.org/TR/css-backgrounds-3/#border-width "CSS border width calculation") must be nonnegative integer pixels. Twice the width must fit both dimensions. Fractional widths may snap and excess widths may enlarge the box.
- Truncate offsets toward zero and apply the remainder in the transform to avoid rounding before scaling.
- For dimensions off the 1/64px grid, use the farther neighboring grid point to bound screen-space error along each axis after transformation. A possible error over 1/64px produces `unsupported-frame-value`. At 128×, rounding 10.005px to 10px changes screen width by 0.64px. Other zoom settings, DPRs, browser versions and injected styles are outside this check.

## Rectangle Shapes

`ShapeGeometry::Rectangle` supplies size and four corner radii. CSS normalizes overlapping radii. The decorative `div` has no inferred label, border or child clip. A missing Fill is transparent.

The shared `stellar_document::shape::evaluate_shape_modifiers` evaluator processes active modifiers in OrderKey order. It composes zero or more Transforms as `identity.then(first).then(next)`, followed by at most one solid Fill and one solid Stroke. It skips inactive entries and rejects other orders, repeated paints, Opacity and other active modifiers. Web export also rejects a valid centered Stroke because a CSS border would change the result. Frame modifier restrictions still apply.

The Frame color, parent-border, visibility and numeric rules apply to Rectangles. The accumulated transform must be invertible. Later edits do not alter an existing snapshot. Antialiasing of transformed curves can vary. A rounded Rectangle emits a nonfatal `browser-rectangle-curve` warning with its node ID. Square corners do not.

## Errors and limitations

Hidden nodes in scope are also validated. Any projection error gives exit status 1, `web-export-failed` and `html: null`. Diagnostics identify the node. No partial HTML is returned.

| Condition | Code |
|---|---|
| Unresolved layout reference | `unsupported-layout` |
| Text, non-Rectangle Shape, Path or Image | `unsupported-node` |
| Frame modifier stack including inactive entries, unsupported Rectangle modifiers, ordering or Stroke | `unsupported-modifier` |
| Invalid component source set | `invalid-component-source` |
| Missing definition, invalid Slot content, unplaceable definition or expansion limit | `unsupported-component-instance` |
| Unresolvable Variant | `invalid-view-variant` |
| Variant changes structure | `unsupported-structure` |
| Rejected Variant Slot change | `rejected-slot-change` |
| Invalid active style defaults | `invalid-style-defaults` |
| No link for a Property override | `unlinked-override` |
| Invalid declaration, exposure, type or direct access | `invalid-override` |
| Missing property or value, invalid type or range | `unwritable-value` |
| Override of a virtual root layout input used by the instance box | `layout-input-value` |
| Binding target is not a single property key without a tail | `unsupported-value-path` |
| Division by zero, unreadable Binding, cycle or other evaluation failure | `binding-evaluation-failed` |
| Unevaluated definition Binding other than a Property link | `binding-not-evaluated` |
| Path clipping | `unsupported-clip` |
| Invalid numeric, border or transform value | `unsupported-frame-value` |
| Only legacy profiles exist with no current default | `unsupported-target-profile` |
| Unknown registry release pinned by the default profile | `target-profile-registry-unavailable` |
| Chunk other than document-manifest or view-tree | `unsupported-record` |
| Cache pointer outside manifest schemas 1 and 2 or other chunk schema 1. Text sources skip this check. | `unsupported-record-schema` |
| Accessibility mapping or static check failure | `accessibility-mapping`, `html-accessibility-check` |

Unknown project chunks and profiles fail at the selected root because the affected subtree cannot be determined. The exporter does not invent semantics, controls, tokens, Variants, Context or Motion.

Scene Bindings use document Context and the project's `default_target_profile` in `stellar.yaml`, resolved against the built-in registry catalog. A profile supplies `platform`, `os_version` and `api_level` and emits a nonfatal `target-profile` diagnostic at the root. A missing profile uses the no-profile environment. The native targets of `stellar export swiftui|appkit|compose` supply their built-in profiles to the same projection.

Property reads and fallback values use saved values. A failed Binding yields a node error. A cycle affects its participating Bindings while other evaluations continue. [Project tokens](../adr/ADR-0219-resolve-project-tokens-in-one-place.md "Token resolution") resolve first. Reading a token without a value fails. Valid Bindings can set dimensions and visibility on saved scene nodes. Instances expose only visibility, lock and name as common fields. Other targets yield `unwritable-value`.

The scope warning is `css-layout-scope` for `css-layout-html` and `fixed-free-frame-only` otherwise. Layout longhands are supported. Responsive behavior, working controls and Text UI are outside this export. A string alone cannot reconstruct font, paragraph and run styles.

Missing project, document, View, Frame or both storage sources gives status 66. Damaged data or an unsupported generation schema gives 65. Argument errors give 64 without JSON on stdout.

## Implementation and verification

`ops::web_frame` selects and checks the stored model. The accessibility source, snapshot, `build_accessibility_ir`, `web::aria::map_accessibility` and static checker supply the document structure. `web::frame::FrameStyle` holds CSS formatter inputs for one element. It adds no new tree representation, PropertyKey, capability registry, dependencies or storage format and invents no missing layout or profile for `CodegenSources`.

```sh
cargo test -p stellar-codegen -p stellar-ops -p stellar-cli
```

- `crates/codegen/src/web/tests.rs` compares semantic HTML in `site_profile_maps_to_golden_html_and_passes_static_check`.
- `crates/ops/src/export_web/tests.rs` checks escaping in `identifiers_are_escaped_and_selectors_point_at_ids`.
- `tools/stellar-cli/tests/export_styles.rs` runs `two_sets_by_two_targets_match_goldens_and_leave_project_bytes_unchanged` against the CLI, checking layout HTML, repeatability and unchanged project bytes.

Browser display requires manual review. Open `view.html` from [Input and execution](#input-and-execution "Extract the HTML page") in the reference Chromium configuration and compare the same View on the canvas.
