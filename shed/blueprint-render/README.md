# blueprint-render

Validates, lays out, and renders Blueprint architecture diagrams to SVG, without a browser.

A Blueprint diagram is a JSON document that says what's in a system and how the parts relate. It
has no coordinates: the layout, routing, and styling are worked out from the node & relationship
types.

```rust
use blueprint_render::ValidatedDocument;
use blueprint_render::svg::SvgOptions;

let document = ValidatedDocument::from_json(
    r#"{
        "$schema": "blueprint/v2.0.0",
        "id": "checkout",
        "title": "Checkout",
        "layout": {"mode": "flow", "direction": "LR"},
        "nodes": {
            "customer": {"type": "actor", "variant": "person", "label": "Customer"},
            "api": {"type": "service", "variant": "api", "label": "Checkout API"},
            "orders": {"type": "datastore", "variant": "database", "label": "Orders"}
        },
        "relationships": {
            "place-order": {"from": "customer", "to": "api", "type": "call", "label": "HTTPS"},
            "save-order": {"from": "api", "to": "orders", "type": "write"}
        }
    }"#,
)?;

let svg = document.render_svg(&SvgOptions::default())?;
```

An invalid document returns a `BlueprintError`, whose diagnostics each have a stable code and the
path of the offending value. `api::description()` lists every supported node type, relationship
type, layout mode, icon, and shape.

Text is measured with the metrics of the [Inter](https://rsms.me/inter/) typeface, so diagrams look
best where Inter is installed.

## Features

- `wasm`: `wasm-bindgen` bindings for validating, editing, and rendering diagrams from JavaScript.

## License

blueprint-render is both MIT and Apache License, Version 2.0 licensed, as found in the
[LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE) files. The icons are from
[Lucide](https://lucide.dev), licensed as found in the [LICENSE-LUCIDE](LICENSE-LUCIDE) file.
