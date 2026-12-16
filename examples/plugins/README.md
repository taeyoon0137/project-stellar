# Example plugins

**English** · [한국어](README.ko.md "한국어 안내서 열기")

These sample packages are used for verification. [Plugin SDK design (ADR-0140)](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md "Read about Plugin SDK design (ADR-0140)") explains the design decisions.

```plaintext
examples/plugins/
├── wasm-batch.stellar-plugin/    JS–WASM batch buffer example (DOM in ui/main.js, computation bridge in ui/compute.js)
└── collab-sample.stellar-plugin/ Collaboration provider example (Stellar has no official service)
```

- The packages include generated copies of SDK files under `ui/sdk/`. The batch example also includes `wasm/compute.wasm`. These files come from `sdk/plugin/`. To regenerate them, run `cargo run -p stellar-plugin-host --bin stellar-plugin-bindgen`. Do not edit the copies by hand. Packages cannot contain symlinks.
- `collab-sample` is for verification. It uses a `relay` with `send` and `onMessage` for remote delivery. The WebView example implements the relay with a same-origin BroadcastChannel. A production provider connects to its own service with the `network` permission. The example writes collaboration metadata only to `plugins/<plugin-id>/session.json`.
- The diff-to-command mapping in `collab-sample` handles only the shared semantic diff keys `VISIBLE`, `LOCKED` and `DISPLAY_NAME`.

The following commands verify the examples.

- `cargo test -p stellar-plugin-host --test boundary_lint` validates the packages, checks for zero boundary lint findings and runs the WASM batch computation.
- `cargo test -p stellar-plugin-host --test collab_two_instance` runs a two-instance smoke test with two copies of the project and type-checks the provider.
