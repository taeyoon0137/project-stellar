# Stellar plugin SDK

**English** · [한국어](README.ko.md "한국어 안내서 열기")

The SDK provides ES modules that run in a plugin WebView without a build step, along with TypeScript declarations. See [Plugin SDK design (ADR-0140)](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md "Read about Plugin SDK design (ADR-0140)") and [Host API and package rules (ADR-0097)](../../docs/adr/ADR-0097-plugin-host-core.md "Read about Host API and package rules (ADR-0097)").

```plaintext
sdk/plugin/
├── stellar-host-api.js / .d.ts   Host RPC client (generated from the IDL, do not edit by hand)
├── wasm.js / .d.ts               WASM loader
├── memory.js / .d.ts             WebAssembly.Memory view helper
├── batch.js / .d.ts              Batch buffer
├── collab.js / .d.ts             Collaboration session (semantic changes, remote commands, session events)
└── examples/
    ├── compute.wasm              Sample computation module (generated)
    └── batch-sum.js / .d.ts      Batch buffer example
```

Plugin packages cannot contain symlinks. Copy the SDK files into the package, for example under `ui/sdk/`.

## WASM loader

```js
import { instantiateWasm } from "./sdk/wasm.js";

const wasm = await instantiateWasm("../wasm/compute.wasm");
wasm.exports.add(2, 3); // A regular JS function call that bypasses Host RPC.
```

- The loader resolves package-relative strings against the document URL or `options.base`. It rejects URLs with a different scheme or host with the error `outside-package`.
- The loader also accepts a `Response`, an `ArrayBuffer`, a typed array or a `WebAssembly.Module`. It uses streaming instantiation for `application/wasm` responses when available.
- The loader has no dependency on the Host client. After instantiation, JS calls WASM exports directly without going through the Stellar Host.

## Memory views and growth

For unshared memory, calling `memory.grow` from JS or WASM detaches the old `ArrayBuffer`. Typed arrays backed by that buffer now have a length of zero. Indexed reads return `undefined` and indexed writes are silently ignored. Each time you request a view, `MemoryViews` checks whether `memory.buffer` has changed and recreates all views if necessary.

```js
import { MemoryViews } from "./sdk/memory.js";

const views = new MemoryViews(wasm.memory);
const ptr = wasm.exports.reserve(bytes); // The module may grow memory here.
views.f32().set(values, ptr >>> 2);      // Get the view again after calling WASM.
```

| API | Behavior |
|---|---|
| `u8()` `i32()` `u32()` `f32()` `f64()` `dataView()` | Returns a view of the entire current memory, refreshing the views first if needed. |
| `refresh()` | Recreates the views and returns `true` if the buffer has changed. |
| `isCurrent(view)` | Checks whether the view uses the current buffer. A result of `false` means the view is stale. |
| `grow(pages)` | Grows memory from JS, immediately refreshes the views and returns the previous page count. |
| `generation` | Counts how many times the views have been created, starting at 1. |

Follow these rules when accessing memory.

- Request a fresh view after calling a WASM export. Avoid keeping views in variables or object fields for long periods.
- If you must retain a view, check `isCurrent(view)` before using it.
- To index a view, divide the byte address by the element size. For f32, use `ptr >>> 2`.

## Batch buffer

Avoid crossing the JS–WASM boundary for each object or property. Copy all values into a single WASM memory buffer, call each computation export once for the batch and read the results in one operation. The WASM module must export `reserve(bytes) -> ptr`.

```js
import { F32Batch } from "./sdk/batch.js";

const batch = new F32Batch(wasm);
const slot = batch.write(values);                 // One Float32Array.set call
wasm.exports.scale_f32(slot.ptr, slot.len, 2);    // One call to scale the batch
const total = wasm.exports.sum_f32(slot.ptr, slot.len);
const scaled = batch.read(slot);                  // Read the whole batch at once
```

- `write` rejects batches that exceed the i32 address range with `too-large`. If the module cannot reserve space, it reports `reserve-failed`.
- `view(slot)` returns a zero-copy view that may become stale after the next WASM call. Use `read` to copy any values you need to keep.
- See `scaleAndSum` in `examples/batch-sum.js`. Avoid calling `exports.add_f32(acc, v)` for every value in a `for` loop.

## Collaboration extensions

A collaboration provider can read document snapshots and semantic diffs, apply validated commands and track the session's selection, cursor and viewport. Stellar has no official collaboration service. The provider handles remote delivery through its own service with the `network` permission.

| Host API | Permission | Behavior |
|---|---|---|
| `document.read_snapshot` | `document.read` | Returns a summary of documents, pages and Views along with the revision. |
| `document.watch` | `document.read` | Sets the current project state as the baseline for semantic comparisons. |
| `document.changes` | `document.read` | Returns up to 500 semantic changes since the baseline using the same projection as `stellar diff`, then advances the baseline. |
| `command.apply` | `document.apply` | Applies commands as `stellar apply` does. Successful edits from this session that start at the baseline revision advance the baseline to prevent echoes. |
| `session.state` | `document.read` | Returns the current document, selection (up to 1,000 items plus the total count), cursor and viewport. |
| `document.changed` event | `document.read` | Signals a revision change. Fetch the details with `document.changes`. |
| `session.changed` event | `document.read` | Reports the latest session state at most once every 100 ms. |

Event messages have the form `{"stellar_rpc":1,"event":"<name>","data":{…}}` and carry no ID. `client.on(event, handler)` returns a function that unsubscribes the handler.

```js
import { createHostClient } from "./sdk/stellar-host-api.js";
import { createCollaborationSession } from "./sdk/collab.js";

const client = createHostClient(globalThis.stellarHostTransport);
const session = createCollaborationSession(client, {
  onLocalChanges: (changes) => relay.send(toCommands(changes)), // The provider sends changes to peers.
  onSessionState: (state) => relay.presence(state),
});
await session.start();
relay.onMessage((message) => session.applyRemote(message.document, message.commands));
```

- `applyRemote` first pulls local changes through `onLocalChanges` to bring the baseline up to the current revision. It then applies remote commands against that revision and retries once on `stale`. Pulls and applies run serially.
- When `truncated` is `true`, more than 500 changes occurred. Resynchronize from a snapshot.
- `globalThis.stellarHostTransport` is the name reserved for the transport that the WebView integration will inject ([WebView transport · ADR-0140 decision 6](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md#decision "Read about WebView transport · ADR-0140 decision 6")).

## DOM work in JavaScript and computation in WASM

An advisory linter scans the package for common violations of this separation. There is no runtime enforcement.

```sh
cargo run -p stellar-plugin-host --bin stellar-plugin-lint -- examples/plugins/wasm-batch.stellar-plugin
```

| Rule | Finding | How to fix it |
|---|---|---|
| `wasm-dom-import` | A WASM module imports a JS function with a DOM-related name. | Move DOM operations into JS and return only values from WASM. |
| `wasm-call-in-loop` | A loop calls `.exports.<name>(` or a local alias obtained through `x = ….exports.<name>` or `{ … } = ….exports`. | Pass all values at once in a batch buffer. |
| `host-rpc-in-frame-loop` | A `requestAnimationFrame` callback calls the Host client. | Batch the calls outside the frame loop. |

The linter prints one JSON object per line. It exits with code 1 for findings or 2 for an invalid package. It ignores comments and strings. The checks are heuristic and may miss violations or flag valid code. The example in `examples/plugins/wasm-batch.stellar-plugin` separates the UI (`ui/main.js`) from the computation bridge (`ui/compute.js`).

## Sample module `examples/compute.wasm`

| Export | Type | Behavior |
|---|---|---|
| `memory` | Memory (1–1024 pages) | Linear memory |
| `add` | `(i32, i32) -> i32` | Adds two integers. |
| `add_f32` | `(f32, f32) -> f32` | Adds scalar values for comparison with batch processing. |
| `reserve` | `(bytes) -> ptr` | Reserves batch buffer space, growing memory if needed. Returns -1 on failure. |
| `sum_f32` | `(ptr, len) -> f32` | Sums `len` f32 values. |
| `scale_f32` | `(ptr, len, k)` | Multiplies `len` f32 values by `k` in place. |

## Verification

- `node sdk/plugin/tests/wasm-runtime.mjs sdk/plugin/examples/compute.wasm` exercises the loader and memory growth fixture and runs the benchmark. Compare the measurements on the final `RESULT` line with the budgets of 250 ns per JS-to-WASM call and 5 ms per batch of 100,000 values. No automated test makes this comparison.
- `deno check sdk/plugin/tests/typecheck.ts` checks the types of the declarations and usage examples.
