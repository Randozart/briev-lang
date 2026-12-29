// ── GLUE Web Generator (WASM-first webstack) ────────────────────────────
// 2026-07-26: Phase 3 — Produces dom-shim.mjs and .d.ts from view bindings
// and WASM state layout. The JS shim reads WASM linear memory at known
// offsets — no JS watchers, no Proxy, no polling.
//
// Architecture:
//   The WASM module exposes a state_layout() function that returns a pointer
//   to a struct in linear memory describing each state field's offset, size,
//   and type. The JS shim reads this at init time to build its binding table.
//   At each transaction commit (term;), the WASM module calls __web_flush_state
//   with a batch of (field_handle, value_ptr, value_len) tuples. JS applies
//   the DOM mutations synchronously and returns.
//
// Trade-off: One FFI crossing per transaction (not per field). This is optimal
// for transactions with 1-5 field mutations (the common case). For transactions
// with 20+ field mutations, a single large batch still beats per-field crossings.
// See docs/architecture/features/rendered-briev-wasm.md.

use std::collections::{HashMap, HashSet};

/// 2026-08-11 (housekeeping, Part 2): convert a Briev literal token to a JS
/// literal — `'str'`/`"str"` → a quoted JS string, `true`/`false` → booleans,
/// numbers pass through.
fn js_literal(s: &str) -> String {
    let s = s.trim();
    if (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
        || (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
    {
        format!("\"{}\"", &s[1..s.len() - 1])
    } else {
        s.to_string()
    }
}

/// Runtime helper shared by every event trigger. It is kept outside the large
/// `generate_dom_shim` format template so that function's source complexity and
/// line count do not grow with each ABI category.
const MARSHAL_TXN_ARG_JS: &str = r#"  _marshalTxnArg(kind, value) {
    // Event handlers receive JS values, while callable parameters use the
    // Briev ABI. String/Blob pointers must be written into linear memory;
    // Bool is normalized to the numeric slot value; Int/Float stay numeric.
    if (kind === "string") return this._writeString(value == null ? "" : String(value));
    if (kind === "bool") return value ? 1 : 0;
    if (kind === "number") return typeof value === "number" ? value : Number(value);
    return value;
  }
"#;

/// Render a validated visibility-condition tree as a JS expression over the
/// per-binding local variables created by `binding_to_js`. Field identifiers
/// are resolved before this call; an absent entry is a compiler bug made
/// explicit as `undefined` rather than a silent truthy value.
fn view_condition_js(
    condition: &crate::view_compiler::ViewCondition,
    vars: &[(String, u32, String)],
) -> String {
    use crate::view_compiler::ViewCondition;
    match condition {
        ViewCondition::Literal(lit) => js_literal(lit),
        ViewCondition::Field(field) => {
            let var = vars
                .iter()
                .find(|(name, _, _)| name == field)
                .map(|(_, _, var)| var.as_str())
                .unwrap_or("undefined");
            format!("Boolean({var})")
        }
        ViewCondition::Compare { field, op, literal } => {
            let var = vars
                .iter()
                .find(|(name, _, _)| name == field)
                .map(|(_, _, var)| var.as_str())
                .unwrap_or("undefined");
            format!("{var} {op} {}", js_literal(literal))
        }
        ViewCondition::Not(inner) => format!("!({})", view_condition_js(inner, vars)),
        ViewCondition::And(terms) => {
            let parts: Vec<String> = terms
                .iter()
                .map(|term| view_condition_js(term, vars))
                .collect();
            format!("({})", parts.join(" && "))
        }
    }
}

/// 2026-10-06 (Phase 3, `.rbv` servable): build the page wrapper for a
/// compiled `<view>`. It references its SIBLING artifacts by BASENAME — the
/// emitter writes `<stem>.mjs` / `<stem>.css` / `<stem>.wasm` beside the html
/// — and the `fetch` is relative, so any static server (or `file://`) resolves
/// them. Extracted from `compile.rs` so it is unit-testable (Rule 17).
///
/// `stem` is the output basename (a full path is reduced to its file name).
/// A compiled stylesheet adds a CSS link. A generated shim adds bootstrap.
pub fn render_index_html(
    view_html: &str,
    stem: &str,
    has_css: bool,
    has_shim: bool,
    page_key: Option<&str>,
) -> String {
    render_index_html_with_head(view_html, stem, has_css, has_shim, (page_key, None))
}

pub fn render_index_html_with_head(
    view_html: &str,
    stem: &str,
    has_css: bool,
    has_shim: bool,
    document: (Option<&str>, Option<&crate::rbv::DocumentHead>),
) -> String {
    let (page_key, head) = document;
    let metadata = head.map(|head| head.render(None)).unwrap_or_default();
    let stem = basename(stem);
    let css_link = if has_css {
        format!("<link rel=\"stylesheet\" href=\"{stem}.css\">\n")
    } else {
        String::new()
    };
    // 2026-10-08 (file-based routing, Part 1b): the page key, when declared in
    // folio.toml [web.pages], is stamped on <body> as data-briev-page="<key>".
    // Provenance only — the compiler never interprets the key as a route.
    let body_attr = page_key
        .map(|k| format!(" data-briev-page=\"{k}\""))
        .unwrap_or_default();
    let bootstrap = if has_shim {
        format!(
            "<script type=\"module\">\n\
             import {{ createApp }} from './{stem}.mjs';\n\
             fetch('{stem}.wasm').then(r => r.arrayBuffer())\n\
               .then(bytes => createApp(new Uint8Array(bytes)));\n\
             </script>\n"
        )
    } else {
        String::new()
    };
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en\">\n\
         <head>\n\
         <meta charset=\"UTF-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\
         {metadata}{css_link}</head>\n\
         <body{body_attr}>\n\
         {view_html}\n\
         {bootstrap}</body>\n\
         </html>\n"
    )
}

/// 2026-10-08 (file-based routing, Part 1b): the bundle-render inputs, bundled
/// into one struct to keep the renderer's parameter count at the Datalog Rule 4
/// limit (≤ 6). Kept additive — the fields are exactly the prior scalars.
pub struct BundleRender {
    pub view_html: String,
    pub stem: String,
    pub css: Option<String>,
    pub shim_src: String,
    pub wasm_bytes: Vec<u8>,
    /// 2026-10-08 (file-based routing): the declared page key (folio.toml
    /// [web.pages]), stamped on <body> as data-briev-page="<key>". None = no
    /// attr (provenance only; the compiler never interprets the key as a route).
    pub page_key: Option<String>,
}

/// 2026-10-06 (web bundling): build a SINGLE self-contained HTML page — inline
/// `<style>`, inline the shim module, and inline the wasm as base64. No
/// external references, so it opens from `file://` and any static host. This is
/// the default `.rbv` output; `--split` keeps the separate assets.
pub fn render_bundle_html(r: &BundleRender) -> String {
    render_bundle_html_with_head(r, None)
}

pub fn render_bundle_html_with_head(
    r: &BundleRender,
    head: Option<&crate::rbv::DocumentHead>,
) -> String {
    let title = basename(&r.stem);
    let metadata = head
        .unwrap_or(&crate::rbv::DocumentHead::default())
        .render(Some(&title));
    let style = r
        .css
        .as_deref()
        .map(|c| format!("<style>\n{c}</style>\n"))
        .unwrap_or_default();
    // 2026-10-08 (file-based routing, Part 1b): stamp the declared page key on
    // <body> as data-briev-page="<key>" (provenance only).
    let body_attr = r
        .page_key
        .as_deref()
        .map(|k| format!(" data-briev-page=\"{k}\""))
        .unwrap_or_default();
    let view_html = r.view_html.as_str();
    // 2026-12-15 (#265): the generated shim defines createApp for
    // bootstrap in both output modes. A static document can have a view and
    // a compiled module without a browser runtime.
    let bootstrap = if r.shim_src.is_empty() {
        String::new()
    } else {
        let shim_src = r.shim_src.as_str();
        let b64 = base64_encode(&r.wasm_bytes);
        format!(
            "<script type=\"module\">\n\
             {shim_src}\n\
             const __briev_wasm = Uint8Array.from(atob(\"{b64}\"), (c) => c.charCodeAt(0));\n\
             createApp(__briev_wasm);\n\
             </script>\n"
        )
    };
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en\">\n\
         <head>\n\
         <meta charset=\"UTF-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\
         {metadata}{style}</head>\n\
         <body{body_attr}>\n\
         {view_html}\n\
         {bootstrap}</body>\n\
         </html>\n"
    )
}

/// 2026-10-08 (file-based routing, Part 1c): the per-file `page.json` manifest
/// written beside the `--split` assets. Provenance only — the compiler stamps
/// its declared identity + the sibling asset names so the stdlib nav
/// generator (Part 2) can wire cross-page links without the compiler knowing
/// what navigation means. Fields:
///   `page`    — the declared page key (from folio.toml [web.pages])
///   `html`    — the emitted `<stem>.html`
///   `wasm`    — the emitted `<stem>.wasm`
///   `shim`    — the emitted `<stem>.mjs`
pub fn render_page_manifest(page_key: &str, stem: &str) -> String {
    let stem = basename(stem);
    format!(
        "{{\n\
         \"page\": \"{page_key}\",\n\
         \"html\": \"{stem}.html\",\n\
         \"wasm\": \"{stem}.wasm\",\n\
         \"shim\": \"{stem}.mjs\"\n\
         }}\n"
    )
}

/// The file name of a path (or the input, if it has none).
fn basename(s: &str) -> &str {
    std::path::Path::new(s)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(s)
}

/// 2026-10-06 (web bundling): standard base64, padded. Kept local and
/// dependency-free — the compiler's `encoding::base64_*` registry entries are
/// no-op stubs (BUGS), so they must not be reused here.
fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let n = ((chunk[0] as u32) << 16)
            | ((*chunk.get(1).unwrap_or(&0) as u32) << 8)
            | (*chunk.get(2).unwrap_or(&0) as u32);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Descriptor for a single state field in WASM linear memory.
/// 2026-07-26: Phase 3 — Emitted by the LLVM backend in state_layout export.
#[derive(Debug, Clone)]
pub struct FieldLayout {
    /// Unique handle for this field. Matches bindings in the view compiler output.
    pub field_handle: u32,
    /// 2026-08-10: The Briev field NAME (e.g. "count"). Compile-time only — the
    /// WASM table carries handle/offset/size/tag, but the Rust-side layout adds
    /// the name so view bindings (whose `signal` is a field name) can map to
    /// handles. Absent in old hardcoded layouts (empty string).
    pub name: String,
    /// Byte offset of this field in WASM linear memory.
    pub offset: u32,
    /// Byte size of this field's value.
    pub size: u32,
    /// 2026-08-11 (Phase 2a3): per-element byte width — a vector field
    /// (`[N x i32]` on wasm32) reports the element width so b-each can derive
    /// the item count from `size`. Non-vector fields report `size`.
    pub element_size: u32,
    /// Type tag for interpreting the value bytes.
    pub type_tag: TypeTag,
}

/// One projected field of a struct/obj collection element used by `b-each`.
/// The materializer flattens these fields row-major into the snapshot; the
/// shim reconstructs a plain JS item object (`item.title`, `item.done`, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionElementField {
    pub name: String,
    pub type_tag: TypeTag,
}

/// Map a primitive value type to the webstack decoder tag. Struct-collection
/// projections include only these fields; aggregate/nested fields are omitted
/// rather than decoded incorrectly.
pub fn web_view_field_tag(ty: &crate::ast::Type) -> Option<TypeTag> {
    use crate::ast::Type;
    if *ty == Type::string() || *ty == Type::char_() || *ty == Type::blob() {
        return Some(TypeTag::String);
    }
    if *ty == Type::bool_() {
        return Some(TypeTag::Bool);
    }
    if *ty == Type::int() {
        return Some(TypeTag::Int);
    }
    // Float fields are a follow-up: the snapshot is an integer word, so
    // decoding a float without an explicit bitcast would be a false render.
    None
}

/// Type tag for interpreting state field values.
/// 2026-07-26: Phase 3 — Used by JS shim to decode value bytes appropriately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeTag {
    Int,
    Float,
    Bool,
    String,
}

impl TypeTag {
    /// 2026-08-10: Derive the JS type tag from a Briev TYPE via its protocol
    /// category (Cast. lanes) — never by matching type names (rule 18).
    /// Matches the webstack normalizer's js_type mapping: Int/UInt/Float →
    /// number, Bool → boolean, String/Char/Data → string, everything else
    /// (structs, collections, Ptr, ...) → Int (the shim's raw-word default).
    pub fn from_protocol_category(cat: Option<&str>) -> TypeTag {
        match cat {
            Some("Int" | "UInt") => TypeTag::Int,
            Some("Float") => TypeTag::Float,
            Some("Bool") => TypeTag::Bool,
            Some("String" | "Char" | "Blob") => TypeTag::String,
            _ => TypeTag::Int,
        }
    }

    fn js_type_name(&self) -> &'static str {
        match self {
            TypeTag::Int => "number",
            TypeTag::Float => "number",
            TypeTag::Bool => "boolean",
            TypeTag::String => "string",
        }
    }

    fn decoder_expr(&self) -> &'static str {
        match self {
            TypeTag::Int => "mem.getInt32(Number(valPtr), true)",
            TypeTag::Float => "mem.getFloat64(Number(valPtr), true)",
            TypeTag::Bool => "mem.getUint8(Number(valPtr), true) !== 0",
            TypeTag::String => {
                "valLen > 0 ? new TextDecoder().decode(new Uint8Array(mem.buffer, valPtr, valLen)) : null"
            }
        }
    }
}

/// Describes the layout of all state fields in WASM linear memory.
/// 2026-07-26: Phase 3 — Read by the JS shim at init time from state_layout() export.
#[derive(Debug, Clone)]
pub struct StateLayout {
    /// Description of the application for naming.
    pub app_name: String,
    /// Offset of the generation counter (u32) in WASM linear memory.
    pub generation_offset: u32,
    /// Offset of the flush buffer in WASM linear memory.
    pub flush_buffer_offset: u32,
    /// Maximum number of entries the flush buffer can hold.
    pub max_flush_entries: u32,
    /// Per-field layout descriptors.
    pub fields: Vec<FieldLayout>,
}

/// Output of the GlueWebGenerator.
/// 2026-07-26: Phase 3 — Two files: the JS runtime shim and TS declarations.
#[derive(Debug, Clone)]
pub struct GlueWebOutput {
    /// JavaScript module: dom-shim.mjs — WasmDomRuntime class.
    pub dom_shim: String,
    /// TypeScript declarations: app.d.ts.
    pub dts: String,
}

/// Generates the JS runtime shim and TS declarations for a WASM-first webstack app.
///
/// 2026-07-26: Phase 3 — Takes compile-time data (state layout, view bindings,
/// protocol mappings) and produces the minimal JS shim that:
///   1. Instantiates the WASM module with __web_flush_state import
///   2. Reads state_layout() export at init to build the binding table
///   3. Applies DOM mutations when __web_flush_state is called
///   4. (Phase 6) Generates import stubs for browser host frgns (DOM/Canvas)
///      and wraps render_frame in requestAnimationFrame loop when present.
pub struct GlueWebGenerator {
    /// The compiled WASM module bytes (or empty during testing).
    wasm_module: Vec<u8>,
    /// View bindings from the view compiler.
    bindings: Vec<crate::view_compiler::Binding>,
    /// Compile-time state layout.
    state_layout: StateLayout,
    /// Protocol mappings from GLUE config (for type resolution).
    protocol_mappings: HashMap<String, crate::glue::config::ProtocolEntry>,
    /// 2026-07-26: Phase 6 — Foreign function declarations for browser host
    /// imports (a `frgn ... from "<path>.js"` on the webstack backend).
    /// Each produces a JS import stub in the WASM instantiation's import object.
    frgn_decls: Vec<crate::ast::top::ForeignBinding>,
    /// 2026-08-11 (Phase 2a2, SPEC 21.4): `b-bind:value` input routing. Maps a
    /// bound field to the UNIQUE transaction that writes it (the write-contract
    /// proof) plus the JS marshalling category for the transaction's sole
    /// parameter. Resolved at build time from the transition-graph write sets
    /// (the same source the flush batch covers) — never guessed at runtime.
    bind_routes: HashMap<String, BindRoute>,
    /// 2026-08-12 (Iterable protocol, slice 4): `b-each` iterable fields that
    /// are generic collections — the shim renders them from a
    /// `__view_items_<field>()` snapshot instead of vector layout bytes.
    collection_iterables: HashSet<String>,
    /// 2026-08-12 (slice 4): the subset whose ELEMENT type is String — the
    /// shim decodes each snapshot word as a `[len][bytes]` string pointer.
    collection_string_iterables: HashSet<String>,
    /// 2026-10-23 (struct b-each): per-iterable field projections for generic
    /// collections whose element is a struct/obj. The snapshot is row-major:
    /// one i64 word per projected field per item.
    collection_struct_iterables: HashMap<String, Vec<CollectionElementField>>,
    /// Callable name → parameter marshalling categories, derived from the Briev
    /// signature and `TypeUniverse` by the frontend. Item-event triggers carry
    /// the per-argument categories into the shim so String arguments become
    /// wasm `[len][bytes]` pointers instead of raw JS strings.
    transaction_param_kinds: HashMap<String, Vec<ParamKind>>,
    /// 2026-10-06 (web host-JS shipping): `name -> JS function expression` for
    /// the web runtime's platform surface. Retained for the legacy
    /// config-driven path; the current browser host module is a `.js` file
    /// (`host_module_src`, host-boundary decision record D7).
    host_fns: HashMap<String, String>,
    /// 2026-10-07 (host-boundary decision record, D7): the raw source of the
    /// web host module(s) referenced by a `.js` `from` path. Inlined verbatim
    /// at module scope — the file IS the host module, so its `export const`
    /// bodies resolve the frgn stubs by name.
    host_module_src: String,
}

/// JS marshalling category for a `b-bind:value` transaction parameter,
/// derived from the Briev parameter type (type-driven — no name matching).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    /// String — write via `_writeString(value)` (pointer into WASM memory).
    String,
    /// Int / Float — `Number(value)`.
    Number,
    /// Bool — checkbox `.checked`.
    Bool,
}

impl ParamKind {
    /// 2026-08-11 (Phase 2a2): derive the marshalling category from the
    /// existing type-tag machinery (protocol category → TypeTag → ParamKind).
    /// No Briev type-name matching.
    pub fn from_type_tag(tag: TypeTag) -> ParamKind {
        match tag {
            TypeTag::String => ParamKind::String,
            TypeTag::Bool => ParamKind::Bool,
            TypeTag::Int | TypeTag::Float => ParamKind::Number,
        }
    }

    /// Stable token embedded in generated JS binding metadata. The shim's
    /// `_marshalTxnArg` consumes the same names, so callability marshalling is
    /// data-driven instead of inferred from a fixture value at runtime.
    pub fn js_kind(self) -> &'static str {
        match self {
            ParamKind::String => "string",
            ParamKind::Bool => "bool",
            ParamKind::Number => "number",
        }
    }
}

/// Build-time routing for a `b-bind:value` binding.
#[derive(Debug, Clone, PartialEq)]
pub struct BindRoute {
    /// The transaction the input event fires on each change.
    pub txn: String,
    /// How the input value is marshalled into the transaction's parameter.
    pub param_kind: ParamKind,
}

impl GlueWebGenerator {
    /// Create a new GlueWebGenerator with compile-time data.
    /// 2026-07-26: Phase 3 — `wasm_module` may be empty during testing.
    /// 2026-07-26: Phase 6 — Add frgn_decls for from #Web import stub generation.
    /// 2026-08-11 (Phase 2a2): b-bind routes are set via `with_bind_routes`
    /// (keeps `new` at 5 params — Praetor Datalog Rule 4).
    pub fn new(
        wasm_module: Vec<u8>,
        bindings: Vec<crate::view_compiler::Binding>,
        state_layout: StateLayout,
        protocol_mappings: HashMap<String, crate::glue::config::ProtocolEntry>,
        frgn_decls: Vec<crate::ast::top::ForeignBinding>,
    ) -> Self {
        GlueWebGenerator {
            wasm_module,
            bindings,
            state_layout,
            protocol_mappings,
            frgn_decls,
            bind_routes: HashMap::new(),
            collection_iterables: HashSet::new(),
            collection_string_iterables: HashSet::new(),
            collection_struct_iterables: HashMap::new(),
            transaction_param_kinds: HashMap::new(),
            host_fns: HashMap::new(),
            host_module_src: String::new(),
        }
    }

    /// 2026-08-11 (Phase 2a2): set the resolved `b-bind:value` routes.
    pub fn with_bind_routes(mut self, routes: HashMap<String, BindRoute>) -> Self {
        self.bind_routes = routes;
        self
    }

    /// 2026-08-12 (Iterable protocol, slice 4): the collection `b-each`
    /// iterable fields (rendered from a snapshot materializer).
    pub fn with_collection_iterables(mut self, fields: HashSet<String>) -> Self {
        self.collection_iterables = fields;
        self
    }

    /// 2026-08-12 (slice 4): the collection `b-each` iterables whose ELEMENT
    /// type is String — the shim decodes snapshot words as strings.
    pub fn with_collection_string_iterables(mut self, fields: HashSet<String>) -> Self {
        self.collection_string_iterables = fields;
        self
    }

    /// 2026-10-23 (struct b-each): install per-iterable struct-field projections.
    pub fn with_collection_struct_iterables(
        mut self,
        fields: HashMap<String, Vec<CollectionElementField>>,
    ) -> Self {
        self.collection_struct_iterables = fields;
        self
    }

    /// Install per-callable parameter marshalling categories for event shims.
    pub fn with_transaction_param_kinds(mut self, kinds: HashMap<String, Vec<ParamKind>>) -> Self {
        self.transaction_param_kinds = kinds;
        self
    }

    /// 2026-10-06 (web host-JS shipping): the web runtime's host functions
    /// (`name -> JS function expression`) from the GLUE `[web]` config.
    pub fn with_host_fns(mut self, host_fns: HashMap<String, String>) -> Self {
        self.host_fns = host_fns;
        self
    }

    /// 2026-10-07 (host-boundary decision record, D7): the raw source of the
    /// web host module(s) named by a `frgn ... from "<path>.js"`. Inlined
    /// verbatim at module scope.
    pub fn with_host_module_src(mut self, src: String) -> Self {
        self.host_module_src = src;
        self
    }

    /// Generate the JS runtime shim and TS declarations.
    /// 2026-07-26: Phase 3 — Produces ES module with WasmDomRuntime class.
    pub fn generate(&self) -> Result<GlueWebOutput, String> {
        let dom_shim = self.generate_dom_shim();
        let dts = self.generate_dts();
        Ok(GlueWebOutput { dom_shim, dts })
    }

    /// Generate the dom-shim.mjs content.
    /// 2026-07-26: Phase 3 — Two sections:
    ///   1. WasmDomRuntime class (instantiate WASM, read layout, apply flushes)
    ///   2. createApp factory function
    fn generate_dom_shim(&self) -> String {
        let bindings_js = self.generate_binding_table();
        let imports_js = self.generate_imports();
        // 2026-10-06 (web host-JS shipping): emit the platform host functions
        // at MODULE SCOPE so the `#Web` frgn import stubs (which call them by
        // name) resolve. Sorted for deterministic output.
        let host_fns_js = {
            let mut names: Vec<&String> = self.host_fns.keys().collect();
            names.sort();
            names
                .iter()
                .map(|n| format!("const {} = {};\n", n, self.host_fns[*n]))
                .collect::<String>()
        };
        let host_module_src = self.host_module_src.as_str();
        let heap_runtime_js = include_str!("web_heap.js");

        format!(
            r#"// dom-shim.mjs — Auto-generated GLUE web runtime for {app_name}
// Reads WASM linear memory at known state offsets.

{host_fns_js}{host_module_src}
{heap_runtime_js}
export class WasmDomRuntime {{
  // 2026-10-25: repeated snapshots preserve unchanged text nodes and observers.
  _setText(element, value) {{
    const text = value == null ? "" : String(value);
    if (element.textContent !== text) element.textContent = text;
  }}
  constructor(wasmBytes) {{
    this._handles = [null];
    this._bindingTable = [];
    // 2026-08-11 (Phase 2a): per-handle view-effect lists. A field can be
    // bound by many elements/directives (`b-text` + `b-when` on different
    // nodes, or two elements reading the same field) — a single override slot
    // per handle would clobber earlier bindings. The default applyFn fans the
    // value out to every registered effect.
    this._viewEffects = new Map();
    this._instance = null;
    this._memory = null;
    this._generationOffset = {generation_offset};
    this._flushBufferOffset = {flush_buffer_offset};
    this._maxFlushEntries = {max_flush_entries};
    this._heap = createWebHeap(() => this._memory);
    // 2026-10-08 (Phase 3.1 stranger probe): keep the init promise so
    // createApp can await it — reading `_instance.exports` before init
    // resolved threw "Cannot read properties of null (reading 'exports')".
    this._ready = this._init(wasmBytes);
  }}

  async _init(wasmBytes) {{
    const importObject = {{
      env: this._buildImports(),
    }};
    const wasm = await WebAssembly.instantiate(wasmBytes, importObject);
    this._instance = wasm.instance;
    this._memory = wasm.instance.exports.memory;
    // 2026-10-08 (Phase 3.1 stranger probe): load the state layout (which
    // populates _bindingTable + the per-handle view-effects that write to the
    // DOM) BEFORE __web_boot. __web_boot emits an initial flush of every state
    // field after init_state; that flush runs _applyFlush against _bindingTable,
    // so the table must be populated or the flush is a no-op and the seeded
    // b-text shows the HTML literal instead of the Briev-side seed.
    this._statePtr = this._instance.exports.__briev_state_ptr
      ? this._instance.exports.__briev_state_ptr()
      : 0;
    const lifecycle = {{ ready: false, pending: [] }};
    this._loadStateLayout(lifecycle);
    // Run init_state into the long-lived @__web_state (and emit the initial
    // flush). EVERY txn export takes `%state` as its first param; the shim
    // passes _statePtr (the exports previously operated on garbage at the wasm
    // heap base when called with no state).
    if (this._instance.exports.__web_boot) this._instance.exports.__web_boot();
    // 2026-12-16 (#294): a late lifecycle handler can write state or start
    // an async request. Replay only after the seed flush and every listener
    // are installed, so boot cannot overwrite its request handle.
    lifecycle.ready = true;
    for (const replay of lifecycle.pending.splice(0)) replay();
    this._startRenderLoop();
  }}

  _buildImports() {{
    return {{
      ...this._heap,
      __web_flush_state: (updatesPtr, count) => {{
        this._applyFlush(updatesPtr, count);
      }},
      // Native syscall shim: browser programs do not use file/OS syscalls.
      // The symbol may remain rooted by the shared prelude; a callable stub
      // keeps the wasm module instantiable without pretending to implement IO.
      briev_syscall: (..._args) => 0,
{imports_js}
    }};
  }}

  _loadStateLayout(lifecycle = null) {{
    const layoutPtr = this._instance.exports.state_layout();
    const mem = new DataView(this._memory.buffer);
    // state_layout table layout:
    //   field_count:    u32 at layoutPtr + 0
    //   generation_off: u32 at layoutPtr + 4
    //   flush_off:      u32 at layoutPtr + 8
    //   max_entries:    u32 at layoutPtr + 12
    //   fields[]:       16 bytes each at layoutPtr + 16
    const fieldCount = mem.getUint32(layoutPtr + 0, true);
    // re-read offsets from WASM module's declared layout
    const genOff = mem.getUint32(layoutPtr + 4, true);
    const flushOff = mem.getUint32(layoutPtr + 8, true);
    if (genOff !== undefined) this._generationOffset = genOff;
    if (flushOff !== undefined) this._flushBufferOffset = flushOff;
    this._bindingTable = [];
    for (let i = 0; i < fieldCount; i++) {{
      const off = layoutPtr + 16 + i * 16;
      const handle = mem.getUint32(off + 0, true);
      const fieldOff = mem.getUint32(off + 4, true);
      const fieldSize = mem.getUint32(off + 8, true);
      const typeTag = mem.getUint32(off + 12, true);
      this._bindingTable[handle] = this._makeBinding(handle, fieldOff, fieldSize, typeTag);
    }}
{bindings_js}
  }}

  _bindLifecycle(event, run, lifecycle) {{
    const fire = () => {{
      if (lifecycle.ready) run();
      else lifecycle.pending.push(run);
    }};
    const ready = document.readyState;
    const missed = event === "load" ? ready === "complete" : ready !== "loading";
    if (missed) fire();
    else window.addEventListener(event, fire, {{ once: true }});
  }}

  _makeBinding(handle, fieldOff, fieldSize, typeTag) {{
    const _this = this;
    // Field offsets are RELATIVE to %State. The backend flush records valPtr
    // as the state pointer + offset; bind that base once so every decoder sees
    // the same address space regardless of where the state chunk lands.
    // 2026-08-10: type-aware value decoding. The flush record's value_ptr
    // points at the field's %State slot: scalars decode from the slot bytes
    // (Int/Float/Bool), String dereferences the pointer stored in the slot.
    let decode;
    if (typeTag === 1) {{
      decode = (valPtr, valLen) => {{
        const mem = new DataView(_this._memory.buffer);
        if (fieldSize === 4) return mem.getFloat32(Number(valPtr), true);
        return mem.getFloat64(Number(valPtr), true);
      }};
    }} else if (typeTag === 2) {{
      decode = (valPtr, valLen) => {{
        const mem = new DataView(_this._memory.buffer);
        return mem.getUint8(Number(valPtr), true) !== 0;
      }};
    }} else if (typeTag === 3) {{
      decode = (valPtr, valLen) => {{
        // The slot holds the string ADDRESS (i64); read it, then the
        // [len][bytes] payload at that address.
        const mem = new DataView(_this._memory.buffer);
        const strPtr = Number(mem.getBigUint64(Number(valPtr), true));
        return _this._readString(strPtr);
      }};
    }} else {{
      decode = (valPtr, valLen) => {{
        const mem = new DataView(_this._memory.buffer);
        return mem.getInt32(Number(valPtr), true);
      }};
    }}
    return {{
      handle,
      fieldOff,
      typeTag,
      decode,
      // 2026-08-11 (Phase 2a3): applyFn receives the flush's value_ptr/value_len
      // too — the b-each renderer reads raw vector slots from WASM (the decoded
      // scalar would lose the array base address). Existing effects ignore the
      // extra args.
      applyFn: function(value, valPtr, valLen) {{
        const fns = _this._viewEffects.get(handle);
        if (fns) for (const fn of fns) fn(value, valPtr, valLen);
      }},
    }};
  }}

  _readString(ptr) {{
    if (!ptr) return null;
    const mem = new Uint8Array(this._memory.buffer);
    // Briev strings: [i64 length][data\0] — read length, then slice data
    const lenView = new DataView(this._memory.buffer);
    const len = Number(lenView.getBigUint64(ptr, true));
    const bytes = mem.slice(Number(ptr) + 8, Number(ptr) + 8 + len);
    return new TextDecoder().decode(bytes);
  }}

  _writeString(str) {{
    // Allocate WASM memory for a Briev string (i64 length + bytes + \0)
    // and return the pointer. Uses Module.malloc or pre-allocated buffer.
    const encoder = new TextEncoder();
    const bytes = encoder.encode(str);
    const ptr = this._heap.malloc(8 + bytes.length + 1);
    const mem = new DataView(this._memory.buffer);
    mem.setBigUint64(ptr, BigInt(bytes.length), true);
    const arr = new Uint8Array(this._memory.buffer);
    arr.set(bytes, ptr + 8);
    arr[ptr + 8 + bytes.length] = 0;
    return ptr;
  }}

{marshal_txn_arg_js}

  _allocateStatic(size) {{
    // 2026-10-21: host strings share the allocator used by compiled code;
    // no guessed free address may overlap the module's stack or globals.
    return this._heap.malloc(size);
  }}

  _startRenderLoop() {{
    if (this._instance.exports.render_frame) {{
      const loop = () => {{
        this._instance.exports.render_frame();
        requestAnimationFrame(loop);
      }};
      requestAnimationFrame(loop);
    }}
  }}

  _serializeState() {{
    const mem = new DataView(this._memory.buffer);
    const state = {{}};
    for (const binding of this._bindingTable) {{
      if (binding) {{
        state[binding.handle] = mem.getUint32(binding.offset, true);
      }}
    }}
    return state;
  }}

  _deserializeState(state) {{
    const mem = new DataView(this._memory.buffer);
    for (const [handle, val] of Object.entries(state)) {{
      const binding = this._bindingTable[Number(handle)];
      if (binding) {{
        mem.setUint32(binding.offset, val, true);
      }}
    }}
  }}

  async hotReload(wasmBytes) {{
    const oldState = this._serializeState();
    const oldHandles = this._handles.slice();
    const newRuntime = new WasmDomRuntime(wasmBytes);
    newRuntime._handles = oldHandles;
    newRuntime._deserializeState(oldState);
    this._instance = newRuntime._instance;
    this._memory = newRuntime._memory;
    this._bindingTable = newRuntime._bindingTable;
    this._loadStateLayout();
  }}

  _applyFlush(updatesPtr, count) {{
    const mem = new DataView(this._memory.buffer);
    // 2026-10-29: snapshot every record BEFORE effects run. A b-each effect
    // can materialize a view and grow wasm memory, detaching this DataView;
    // reading the next record from it then throws (fake-peer catalogue OOB).
    const records = new Array(count);
    let off = updatesPtr;
    for (let i = 0; i < count; i++) {{
      const handle = mem.getUint32(off, true); off += 4;
      const valPtr = mem.getUint32(off, true); off += 4;
      const valLen = mem.getUint32(off, true); off += 4;
      records[i] = {{ handle, valPtr, valLen }};
    }}
    for (const record of records) {{
      const binding = this._bindingTable[record.handle];
      if (binding) {{
        // 2026-08-10: decode by the field's type tag (Int/Float/Bool raw
        // values from the slot; String dereferences the stored pointer).
        // The flush carries the actual aligned address, including padding.
        // Keep the address, never a DataView that memory growth can detach.
        binding.slot = record.valPtr;
        const value = binding.decode ? binding.decode(record.valPtr, record.valLen) : null;
        // 2026-08-11 (Phase 2a3): pass valPtr/valLen so b-each can read the
        // raw vector slots.
        binding.applyFn(value, record.valPtr, record.valLen);
      }}
    }}
  }}

  _registerViewEffect(handle, fn) {{
    if (!this._viewEffects.has(handle)) this._viewEffects.set(handle, []);
    this._viewEffects.get(handle).push(fn);
  }}

  _signal(handle) {{
    const binding = this._bindingTable[handle];
    return binding.decode(binding.slot);
  }}

  _txn(name) {{
    // 2026-08-11 (Phase 2a3): a callable txn exports as `@<name>`, a reactive
    // txn as `@txn_<name>`. Resolve either so the DOM can fire both.
    // 2026-08-12 (slice 4): prepend the state pointer — every txn export
    // takes `%state` as its first param.
    const fn = this._instance.exports[name] || this._instance.exports["txn_" + name];
    if (!fn) return fn;
    return (...args) => fn(this._statePtr, ...args);
  }}

  get generation() {{
    if (!this._memory) return 0;
    const mem = new DataView(this._memory.buffer);
    return mem.getUint32(this._generationOffset, true);
  }}

  set generation(val) {{
    if (!this._memory) return;
    const mem = new DataView(this._memory.buffer);
    mem.setUint32(this._generationOffset, val, true);
  }}
}}

export async function createApp(wasmBytes) {{
  const runtime = new WasmDomRuntime(wasmBytes);
  // 2026-10-08 (Phase 3.1 stranger probe): the constructor fires `_init`
  // (async) but does not await it, so reading `runtime._instance.exports`
  // synchronously here threw "Cannot read properties of null (reading
  // 'exports')" in a real browser. Await the init promise before returning
  // the exports.
  if (runtime._ready) await runtime._ready;
  return runtime._instance.exports;
}}
"#,
            app_name = self.state_layout.app_name,
            generation_offset = self.state_layout.generation_offset,
            flush_buffer_offset = self.state_layout.flush_buffer_offset,
            max_flush_entries = self.state_layout.max_flush_entries,
            bindings_js = bindings_js,
            imports_js = imports_js,
            marshal_txn_arg_js = MARSHAL_TXN_ARG_JS,
        )
    }

    /// Serialize one item-trigger binding's callable metadata, including the
    /// signature-derived parameter marshalling categories. Shared by the
    /// collection and scalar-vector emitters so both use the same ABI seam.
    fn item_trigger_metadata(&self, event: &str, txn: &str, params: &[String]) -> String {
        let kinds: Vec<&str> = self
            .transaction_param_kinds
            .get(txn)
            .map(|kinds| kinds.iter().map(|kind| kind.js_kind()).collect())
            .unwrap_or_default();
        format!(", event: {event:?}, txn: {txn:?}, params: {params:?}, paramKinds: {kinds:?}")
    }

    /// Emit the bounded item-expression evaluator shared by the scalar-vector
    /// and collection `b-each` renderers. This mirrors `b-show`'s validated
    /// field/literal, negation and `&&` grammar without invoking JavaScript
    /// `eval`; unsupported expressions never reach code generation.
    fn item_expression_evaluator_js(&self, item_name: &str) -> String {
        format!(
            r#"const itemValue = (token, item) => {{
  token = token.trim();
  if (token === {item_name:?}) return item;
  if (token.length >= 2 && (token.charCodeAt(0) === 39 || token.charCodeAt(0) === 34) && token[token.length - 1] === token[0]) return token.slice(1, -1);
  const prefix = {item_name:?} + ".";
  if (token.startsWith(prefix)) return item[token.slice(prefix.length)];
  if (token === "true") return true;
  if (token === "false") return false;
  if (token !== "" && !Number.isNaN(Number(token))) return Number(token);
  return undefined;
}};
const itemSplitAnd = (expr) => {{
  const parts = [];
  let start = 0;
  let quote = 0;
  for (let i = 0; i < expr.length; i++) {{
    const c = expr.charCodeAt(i);
    if (quote) {{ if (c === quote) quote = 0; continue; }}
    if (c === 39 || c === 34) {{ quote = c; continue; }}
    if (c === 38 && expr.charCodeAt(i + 1) === 38) {{
      parts.push(expr.slice(start, i));
      i++;
      start = i + 1;
    }}
  }}
  parts.push(expr.slice(start));
  return parts;
}};
const itemCompare = (expr) => {{
  let quote = 0;
  for (let i = 0; i < expr.length; i++) {{
    const c = expr.charCodeAt(i);
    if (quote) {{ if (c === quote) quote = 0; continue; }}
    if (c === 39 || c === 34) {{ quote = c; continue; }}
    for (const op of ["==", "!=", "<=", ">=", "<", ">"]) {{
      if (expr.startsWith(op, i)) return [i, op];
    }}
  }}
  return null;
}};
const itemAtom = (expr, item) => {{
  const e = expr.trim();
  const direct = itemValue(e, item);
  if (direct !== undefined) return direct;
  const found = itemCompare(e);
  if (!found) return Boolean(item);
  const i = found[0], op = found[1];
  const l = e.slice(0, i).trim(), r = e.slice(i + op.length).trim();
  const lv = itemValue(l, item), rv = itemValue(r, item);
  switch (op) {{
    case "==": return lv === rv;
    case "!=": return lv !== rv;
    case "<=": return lv <= rv;
    case ">=": return lv >= rv;
    case "<": return lv < rv;
    case ">": return lv > rv;
  }}
  return false;
}};
const evalItem = (expr, item) => {{
  const parts = itemSplitAnd(expr.trim());
  if (parts.length > 1) return parts.every((part) => Boolean(evalItem(part, item)));
  let e = parts[0].trim();
  let negated = false;
  while (e.startsWith("!")) {{ negated = !negated; e = e.slice(1).trim(); }}
  const value = itemAtom(e, item);
  return negated ? !Boolean(value) : value;
}};"#,
            item_name = item_name
        )
    }

    /// 2026-08-12 (Iterable protocol, slice 4): a `b-each` over a COLLECTION
    /// iterable. The shim calls the `__view_items_<field>(statePtr)` wasm
    /// materializer — which drives the collection's own op Count/op At into a
    /// `[len][word…]` snapshot the shim CAN index — and renders one template
    /// clone per item, reconciled by key, exactly like the vector renderer.
    /// Element words are i64 (Int items for now; String/struct elements are a
    /// documented follow-up that decodes each word by the element type tag).
    fn emit_collection_each(
        &self,
        iterable: &str,
        item_name: &str,
        template_html: &str,
        container_id: &str,
        item_bindings: &[crate::view_compiler::ItemBinding],
        key_expr: &str,
        el: &str,
    ) -> String {
        let key = key_expr.trim();
        let item_prefix = format!("{}.", item_name);
        if key != item_name && !key.starts_with(&item_prefix) {
            return String::new();
        }
        let Some(handle) = self.field_handle_for_signal(iterable) else {
            return String::new();
        };
        let ibs: Vec<String> = item_bindings
            .iter()
            .map(|ib| {
                let (kind, expr) = match &ib.directive {
                    crate::view_compiler::ItemDirective::Text { signal } => {
                        ("text", signal.as_str())
                    }
                    crate::view_compiler::ItemDirective::Class { .. } => ("class", ""),
                    crate::view_compiler::ItemDirective::Show { expr } => ("show", expr.as_str()),
                    crate::view_compiler::ItemDirective::When { expr } => ("when", expr.as_str()),
                    crate::view_compiler::ItemDirective::Trigger { .. } => ("trigger", ""),
                    crate::view_compiler::ItemDirective::Style { value, .. } => {
                        ("style", value.as_str())
                    }
                    crate::view_compiler::ItemDirective::Attr { value, .. } => {
                        ("attr", value.as_str())
                    }
                };
                let extra = match &ib.directive {
                    crate::view_compiler::ItemDirective::Trigger { event, txn, params } => {
                        self.item_trigger_metadata(event, txn, params)
                    }
                    crate::view_compiler::ItemDirective::Class { pairs } => {
                        let cls: Vec<String> = pairs
                            .iter()
                            .map(|(cls_name, cls_expr)| format!("[{cls_name:?}, {cls_expr:?}]"))
                            .collect();
                        format!(", cls: [{}]", cls.join(", "))
                    }
                    crate::view_compiler::ItemDirective::Style { name, .. }
                    | crate::view_compiler::ItemDirective::Attr { name, .. } => format!(
                        ", name: {}",
                        serde_json::to_string(name).unwrap_or_else(|_| "\"\"".to_string())
                    ),
                    _ => String::new(),
                };
                format!(
                    "{{ marker: {m}, kind: {kind:?}, expr: {expr_json}{extra} }}",
                    expr_json = serde_json::to_string(expr).unwrap_or_else(|_| "\"\"".to_string()),
                    m = ib.marker
                )
            })
            .collect();
        let ibs_js = format!("[{}]", ibs.join(", "));
        let materializer = format!("__view_items_{}", iterable);
        // 2026-08-12 (slice 4): a String-element collection materializes the
        // string POINTERS — the shim reads each `[len][bytes]` string. An Int
        // element is the raw number.
        let is_string_items = self.collection_string_iterables.contains(iterable);
        let item_eval = self.item_expression_evaluator_js(item_name);
        let item_reader = if let Some(fields) = self.collection_struct_iterables.get(iterable) {
            let mut js = format!(
                "const __row = snapPtr + 8 + i * {} * 8;\n             const item = {{}};",
                fields.len()
            );
            for (index, field) in fields.iter().enumerate() {
                let offset = index * 8;
                let assign = match field.type_tag {
                    TypeTag::String => format!(
                        "const __w{index} = Number(dv.getBigInt64(__row + {offset}, true));\
                         const __sp{index} = Number(BigInt.asUintN(32, BigInt(__w{index})));\
                         item[{}] = this._readString(__sp{index});",
                        serde_json::to_string(&field.name).unwrap_or_else(|_| "\"\"".to_string()),
                    ),
                    TypeTag::Bool => format!(
                        "item[{}] = Number(dv.getBigInt64(__row + {offset}, true)) !== 0;",
                        serde_json::to_string(&field.name).unwrap_or_else(|_| "\"\"".to_string()),
                    ),
                    TypeTag::Int | TypeTag::Float => format!(
                        "item[{}] = Number(dv.getBigInt64(__row + {offset}, true));",
                        serde_json::to_string(&field.name).unwrap_or_else(|_| "\"\"".to_string()),
                    ),
                };
                js.push_str("\n             ");
                js.push_str(&assign);
            }
            js
        } else if is_string_items {
            "const __word = Number(dv.getBigInt64(snapPtr + 8 + i * 8, true));\
             const __sp = Number(BigInt.asUintN(32, BigInt(__word)));\
             const __len = Number(dv.getBigInt64(__sp, true));\
             const __bytes = new Uint8Array(this._memory.buffer, __sp + 8, __len);\
             const item = new TextDecoder().decode(__bytes);"
                .to_string()
        } else {
            "const item = Number(dv.getBigInt64(snapPtr + 8 + i * 8, true));".to_string()
        };
        format!(
            "(() => {{\n\
             \x20         const anchor = {el};\n\
             \x20         if (!anchor) return;\n\
             \x20         const container = anchor.parentNode;\n\
             \x20         if (!container) return;\n\
             \x20         const tagName = anchor.tagName.toLowerCase();\n\
             \x20         const templateInner = {template_html:?};\n\
             \x20         anchor.remove();\n\
             \x20         const itemBindings = {ibs_js};\n\
             \x20         {item_eval}\n\
             \x20         const itemKey = (expr, item) => {{\n\
             \x20           const v = itemValue(expr.trim(), item);\n\
             \x20           return String(v === undefined ? item : v);\n\
             \x20         }};\n
             \x20         const applyItem = (el, item, bindTriggers) => {{ el.__brievItem = item;\n\
             \x20           for (const ib of itemBindings) {{\n\
             \x20             const target = ib.marker === 0 ? el : el.querySelector('[data-itm=\"' + ib.marker + '\"]');\n\
             \x20             if (!target) continue;\n\
             \x20             if (ib.kind === \"text\") this._setText(target, evalItem(ib.expr, item));\n\
             \x20             else if (ib.kind === \"class\") {{ for (const [name, expr] of (ib.cls || [])) target.classList.toggle(name, Boolean(evalItem(expr, item))); }}\n\
             \x20             else if (ib.kind === \"style\") target.style.setProperty(ib.name, evalItem(ib.expr, item));\n\
             \x20             else if (ib.kind === \"attr\") target.setAttribute(ib.name, evalItem(ib.expr, item));\n\
             \x20             else if (ib.kind === \"show\") target.style.display = evalItem(ib.expr, item) ? '' : 'none';\n\
             \x20             else if (ib.kind === \"when\") target.style.display = evalItem(ib.expr, item) ? '' : 'none';\n\
             \x20             else if (ib.kind === \"trigger\" && bindTriggers) {{\n\
             \x20               target.addEventListener(ib.event, () => this._txn(ib.txn)(...(ib.params.length ? ib.params.map(p => evalItem(p, el.__brievItem)) : [el.__brievItem]).map((v, i) => this._marshalTxnArg((ib.paramKinds || [])[i], v))));\n\
             \x20             }}\n\
             \x20           }}\n\
             \x20         }};\n\
             \x20         let rendered = new Map();\n\
             \x20         this._registerViewEffect({handle}, () => {{\n\
             \x20           const snapPtr = this._instance.exports['{materializer}'](this._statePtr);\n\
             \x20           if (!snapPtr) return;\n\
             \x20           const dv = new DataView(this._memory.buffer);\n\
              \x20           const n = Number(dv.getBigInt64(snapPtr, true));\n\
              \x20           const seen = new Set();\n\
             \x20           // Keyed reconcile: only move rows that are out of order.\n\
             \x20           let cursor = container.firstChild;\n\
              \x20           for (let i = 0; i < n; i++) {{\n\
              \x20             {item_reader}\n\
              \x20             const key = itemKey({key_expr:?}, item);\n\
              \x20             seen.add(key);\n\
              \x20             let el2 = rendered.get(key);\n\
              \x20             const isNew = !el2;\n\
              \x20             if (isNew) {{\n\
              \x20               el2 = document.createElement(tagName);\n\
              \x20               el2.innerHTML = templateInner;\n\
             \x20               rendered.set(key, el2);\n\
             \x20             }}\n\
             \x20             // Move only when the row is not already at the cursor.\n\
             \x20             if (el2 === cursor) {{\n\
             \x20             cursor = cursor.nextSibling;\n\
             \x20           }} else {{\n\
             \x20             if (typeof container.moveBefore === 'function' && el2.isConnected) container.moveBefore(el2, cursor); else {{\n\
             \x20             const a = document.activeElement, f = a && el2.contains(a) ? a : null;\n\
             \x20             container.insertBefore(el2, cursor);\n\
             \x20             if (f && f.isConnected && document.activeElement !== f && f.focus) f.focus({{preventScroll: true}});\n\
             \x20           }}\n\
             \x20           }}\n\
             \x20             // Existing keyed nodes still need field updates (toggle\n\
             \x20             // done=true must re-render, not only create).\n\
             \x20             applyItem(el2, item, isNew);\n\
             \x20           }}\n\
             \x20           for (const [key, el2] of rendered) {{\n\
             \x20             if (!seen.has(key)) {{\n\
             \x20               el2.remove();\n\
             \x20               rendered.delete(key);\n\
             \x20             }}\n\
             \x20           }}\n\
             \x20         }});\n\
             \x20       }})();",
            handle = handle,
            template_html = template_html,
            materializer = materializer,
            item_reader = item_reader,
            key_expr = key_expr,
        )
    }

    /// Resolve whole signal arguments at event time after the seed flush.
    fn trigger_value(&self, txn: &str, index: usize, value: &str) -> String {
        let signal = crate::view_compiler::trigger_signal(value)
            .and_then(|name| self.field_handle_for_signal(name));
        let expression =
            signal.map_or_else(|| value.to_owned(), |id| format!("this._signal({id})"));
        let kind = self
            .transaction_param_kinds
            .get(txn)
            .and_then(|args| args.get(index));
        match kind {
            Some(k @ (ParamKind::String | ParamKind::Bool)) => {
                format!("this._marshalTxnArg({:?}, {expression})", k.js_kind())
            }
            _ => expression,
        }
    }

    /// Generate per-binding apply functions from view compiler bindings.
    /// 2026-07-26: Phase 3 — Each binding directive (Text, Show, Trigger, etc.)
    /// produces a JS apply function that wires the binding-table entry for the
    /// bound state field to the DOM element.
    /// 2026-08-10: real wiring — signal (a Briev field name) is mapped to the
    /// state_layout handle, and the emitted JS overrides that handle's
    /// binding-table applyFn with the DOM mutation. Previously a placeholder
    /// (comments only). Trigger directives wire event listeners that call the
    /// WASM transaction export. Emitted inside _loadStateLayout so the default
    /// _makeBinding entries exist before the overrides.
    fn generate_binding_table(&self) -> String {
        if self.bindings.is_empty() {
            return String::new();
        }

        let mut out = String::new();
        for binding in &self.bindings {
            let js = self.binding_to_js(binding);
            out.push_str(&format!(
                "    // binding: {} {:?}\n",
                binding.element_id, binding.directive
            ));
            if !js.is_empty() {
                out.push_str(&format!("    {}\n", js));
            }
        }
        out
    }

    /// Map a binding's signal (Briev field name) to its state_layout handle.
    /// 2026-08-10: the state_layout fields carry `name`; a binding whose signal
    /// names a field resolves to that field's handle. Unresolved signals (e.g.
    /// compound expressions) fall back to `None` — the binding is left to the
    /// default (log-only) applyFn rather than guessed.
    /// 2026-08-11: resolve a directive signal to its state-layout handle.
    /// A view expression like `items::Size` binds to the root field `items` —
    /// the `::X` reflection suffix is a projection applied on top of the
    /// field's value, so handle lookup uses the head only. Shared root_signal
    /// lives in view_compiler.rs (also used by verify_srbv — DRY).
    fn field_handle_for_signal(&self, signal: &str) -> Option<u32> {
        let (root, _) = crate::view_compiler::root_signal(signal);
        self.state_layout
            .fields
            .iter()
            .find(|f| f.name == root)
            .map(|f| f.field_handle)
    }

    /// Emit the flush-driven visibility effect for one `b-show`/`b-hide`
    /// binding. Every referenced condition field gets an effect that refreshes
    /// the cached value and re-evaluates the whole condition, so conjunctions
    /// cannot go stale when a non-first field changes.
    fn visibility_binding_to_js(&self, el: &str, expr: &str, hidden: bool) -> String {
        let Ok(condition) = crate::view_compiler::parse_view_condition(expr) else {
            return String::new();
        };
        let referenced = condition.fields();
        if referenced.is_empty() {
            return String::new();
        }
        let mut vars: Vec<(String, u32, String)> = Vec::with_capacity(referenced.len());
        for (index, field) in referenced.iter().enumerate() {
            let Some(handle) = self.field_handle_for_signal(field) else {
                return String::new();
            };
            vars.push(((*field).to_string(), handle, format!("__briev_v{index}")));
        }
        let cond = view_condition_js(&condition, &vars);
        let hidden_lit = if hidden { "true" } else { "false" };
        let mut js = format!(
            "(() => {{\n\
             \x20         const el = {el};\n\
             \x20         if (!el) return;\n"
        );
        for (_, _, var) in &vars {
            js.push_str(&format!("        let {var};\n"));
        }
        js.push_str("        const applyVisibility = () => {\n");
        js.push_str(&format!(
            "          el.style.display = ({hidden_lit} ? !({cond}) : ({cond})) ? '' : 'none';\n"
        ));
        js.push_str("        };\n");
        for (_, handle, var) in &vars {
            js.push_str(&format!(
                "        this._registerViewEffect({handle}, (value) => {{ {var} = value; applyVisibility(); }});\n"
            ));
        }
        js.push_str("      })();");
        js
    }

    /// Convert a single view binding to a JS apply function.
    /// 2026-08-11 (Phase 2a): every per-field binding registers a view effect
    /// with `_registerViewEffect(handle, fn)` — the default applyFn fans each
    /// flush value out to ALL registered effects, so two elements binding the
    /// same field (or `b-text` + `b-when` on one field) both react. Previously
    /// each binding replaced `this._bindingTable[H].applyFn`, and the last one
    /// emitted silently won.
    fn binding_to_js(&self, binding: &crate::view_compiler::Binding) -> String {
        use crate::view_compiler::Directive;
        let element = binding.element_id.trim();
        let el = format!("document.getElementById({:?})", element);
        match &binding.directive {
            Directive::Text { signal } => {
                let (root, proj) = crate::view_compiler::root_signal(signal);
                let Some(handle) = self.field_handle_for_signal(root) else {
                    return String::new();
                };
                // 2026-08-11: apply `::X` reflection projections inline in JS.
                // `::Length` on a string/collection → `.length`; other
                // reflections pass through as a property access. 2026-08-14
                // (§6b.5): a `Count#(field)` view signal projects `Count` →
                // the materialized array's `.length`. `::Size` is deleted.
                let mut apply_value = "value".to_string();
                for p in &proj {
                    match *p {
                        "Length" | "Count" => apply_value.push_str(".length"),
                        other => {
                            apply_value.push('.');
                            apply_value.push_str(other);
                        }
                    }
                }
                format!(
                    "this._registerViewEffect({handle}, (value) => {{\n\
                     \x20         const el = {el};\n\
                     \x20         if (el) this._setText(el, {apply_value});\n\
                     \x20       }});"
                )
            }
            Directive::Show { expr } | Directive::Hide { expr } => {
                let hidden = matches!(binding.directive, Directive::Hide { .. });
                self.visibility_binding_to_js(&el, expr, hidden)
            }
            Directive::When { expr } => {
                // 2026-08-11 (Phase 2a, SPEC 21.4): `b-when` structurally
                // mounts/unmounts the subtree — the element is present iff the
                // condition field is truthy. The element starts in the DOM as
                // authored (consistent with every other binding: the DOM shows
                // authored content until the first flush). On the first falsy
                // flush the element is detached, its position marked with a
                // comment anchor, and a template snapshot kept; truthy flushes
                // re-insert a fresh clone (identity is NOT preserved — that is
                // the `b-show` distinction). The IIFE closes over the per-node
                // mount state so it survives across flushes.
                let (root, _) = crate::view_compiler::condition_root_signal(expr);
                let Some(handle) = self.field_handle_for_signal(root) else {
                    return String::new();
                };
                // 2026-08-12 (2b3): the shim EVALUATES the b-when comparison on
                // flush (`step == 0` → `value == 0`) — the raw value alone
                // would mount on `step != 0`.
                let cond = Self::simple_expr_js(expr, "value");
                format!(
                    "(() => {{\n\
                     \x20         const el = {el};\n\
                     \x20         if (!el) return;\n\
                     \x20         let anchor = null;\n\
                     \x20         let template = null;\n\
                     \x20         let mounted = true;\n\
                     \x20         this._registerViewEffect({handle}, (value) => {{\n\
                     \x20           const show = ({cond}) ? true : false;\n\
                      \x20           if (show && !mounted) {{\n\
                      \x20             anchor.parentNode.insertBefore(template.cloneNode(true), anchor);\n\
                      \x20             mounted = true;\n\
                      \x20           }} else if (!show && mounted) {{\n\
                      \x20             template = template || el.cloneNode(true);\n\
                      \x20             anchor = document.createComment('b-when');\n\
                      \x20             el.parentNode.insertBefore(anchor, el);\n\
                      \x20             // 2026-08-12 (2b3 slice 3): unmounting a subtree\n\
                      \x20             // releases any component instances inside it — fire their\n\
                      \x20             // reset TXN (contract + flush) so a remount starts fresh.\n\
                      \x20             el.querySelectorAll('[data-instance]').forEach((m) => {{\n\
                      \x20               const inst = m.getAttribute('data-instance');\n\
                      \x20               const reset = this._txn('__reset_' + inst.replace('.', '_'));\n\
                      \x20               if (reset) reset();\n\
                      \x20             }});\n\
                      \x20             el.remove();\n\
                      \x20             mounted = false;\n\
                      \x20           }}\n\
                      \x20         }});\n\
                      \x20       }})();",
                    cond = cond
                )
            }
            Directive::Bind { target } => {
                // 2026-08-11 (Phase 2a2, SPEC 21.4): `b-bind:value="field"` wires
                // the `input` event to the UNIQUE transaction that writes the
                // field (resolved at build time — the write-contract proof).
                // The value is marshalled by the transaction's sole parameter
                // type: String → `_writeString` (pointer), Int/Float → Number,
                // Bool → checkbox `.checked`. No silent guesses — an unresolvable
                // route is a build-time error, not an inert input.
                let Some(route) = self.bind_routes.get(target) else {
                    return String::new();
                };
                let route_txn = &route.txn;
                match route.param_kind {
                    ParamKind::String => {
                        format!(
                            "(() => {{\n\
                             \x20         const el = {el};\n\
                             \x20         if (!el) return;\n\
                             \x20         el.addEventListener('input', () => {{\n\
                             \x20           const ptr = this._writeString(el.value);\n\
                             \x20           this._txn({route_txn:?})(ptr);\n\
                             \x20         }});\n\
                             \x20       }})();"
                        )
                    }
                    ParamKind::Number => {
                        format!(
                            "(() => {{\n\
                             \x20         const el = {el};\n\
                             \x20         if (!el) return;\n\
                             \x20         el.addEventListener('input', () => {{\n\
                             \x20           this._txn({route_txn:?})(Number(el.value) || 0);\n\
                             \x20         }});\n\
                             \x20       }})();"
                        )
                    }
                    ParamKind::Bool => {
                        format!(
                            "(() => {{\n\
                             \x20         const el = {el};\n\
                             \x20         if (!el) return;\n\
                             \x20         el.addEventListener('change', () => {{\n\
                             \x20           this._txn({route_txn:?})(el.checked ? 1 : 0);\n\
                             \x20         }});\n\
                             \x20       }})();"
                        )
                    }
                }
            }
            Directive::Trigger {
                event,
                txn,
                params,
                scope,
            } => {
                // 2026-08-10: wire a DOM event listener that calls the WASM
                // transaction export (b._instance.exports[<txn>]) with the
                // binding's static params. The listener is attached once, at
                // shim init, outside the per-flush binding table.
                // 2026-10-07 (popstate): a `b-window:` trigger binds the
                // WINDOW (`window.addEventListener`), not the element — the
                // element-scope triggers (`b-trigger:`/`b-on:`) keep
                // `el.addEventListener`. Same `_txn` resolution either way.
                let arg_str = if params.is_empty() {
                    String::new()
                } else {
                    let args: Vec<String> = params
                        .iter()
                        .enumerate()
                        .map(|(i, (_, v))| self.trigger_value(txn, i, v))
                        .collect();
                    // _txn owns the state argument; a leading comma made the
                    // generated module syntactically invalid.
                    args.join(", ")
                };
                if *scope == crate::view_compiler::TriggerScope::Window {
                    window_trigger_js(event, txn, &arg_str)
                } else {
                    format!(
                        "(() => {{\n\
                         \x20         const el = {el};\n\
                         \x20         if (el) el.addEventListener({event:?}, (event) => this._txn({txn:?})({arg_str}));\n\
                         \x20       }})();"
                    )
                }
            }
            Directive::Each {
                iterable,
                item_name,
                template_html,
                container_id,
                item_bindings,
                key_expr,
            } => {
                // 2026-08-11 (Phase 2a3): a vector-field iteration renderer.
                // On each flush of the iterable field, read `count` i64 slots
                // from valPtr (the array base), render one fresh template clone
                // per item, and reconcile by key (b-key). Item-scoped
                // directives apply to each clone (marker 0 = the clone root,
                // marker N = [data-itm="N"]).
                let Some(handle) = self.field_handle_for_signal(iterable) else {
                    return String::new();
                };
                let field = self
                    .state_layout
                    .fields
                    .iter()
                    .find(|f| f.field_handle == handle);
                let Some(field) = field else {
                    return String::new();
                };
                // 2026-08-12 (Iterable protocol, slice 4): a COLLECTION
                // iterable renders from the `__view_items_<field>()` snapshot —
                // the wasm materializer drives the collection's own op Count/
                // op At into `[len][word…]`, which the shim CAN index (the
                // heap List's flush bytes are just the handle and cannot be).
                if self.collection_iterables.contains(iterable.as_str()) {
                    return self.emit_collection_each(
                        iterable.as_str(),
                        item_name.as_str(),
                        template_html.as_str(),
                        container_id.as_str(),
                        item_bindings,
                        key_expr.as_str(),
                        el.as_str(),
                    );
                }
                // 2026-08-11 (housekeeping 1b): only a VECTOR field is
                // iterable — for a scalar field element_size == size (one
                // "element" the whole value), and a heap List is a pointer
                // row the slot reader cannot index. Emit no renderer (the
                // compile-side warning explains; never a wrong render).
                if field.element_size == 0 || field.element_size >= field.size {
                    return String::new();
                }
                // 2026-08-11 (Phase 2a3): item count = field size / element
                // width. Vector slots are width-aware (i32 on wasm32, i64 on
                // x86_64), so the reader + stride follow element_size.
                let elem_size = field.element_size.max(1);
                let count = field.size / elem_size;
                let slot_reader = if elem_size >= 8 {
                    "Number(dv.getBigInt64(valPtr + i * 8, true))"
                } else {
                    "dv.getInt32(valPtr + i * 4, true)"
                };
                // Serialize the item-scoped directives.
                let ibs: Vec<String> = item_bindings
                    .iter()
                    .map(|ib| {
                        let (kind, expr) = match &ib.directive {
                            crate::view_compiler::ItemDirective::Text { signal } => {
                                ("text", signal.as_str())
                            }
                            crate::view_compiler::ItemDirective::Class { .. } => ("class", ""),
                            crate::view_compiler::ItemDirective::Show { expr } => {
                                ("show", expr.as_str())
                            }
                            crate::view_compiler::ItemDirective::When { expr } => {
                                ("when", expr.as_str())
                            }
                            crate::view_compiler::ItemDirective::Trigger { .. } => ("trigger", ""),
                            crate::view_compiler::ItemDirective::Style { value, .. } => {
                                ("style", value.as_str())
                            }
                            crate::view_compiler::ItemDirective::Attr { value, .. } => {
                                ("attr", value.as_str())
                            }
                        };
                        let extra = match &ib.directive {
                            crate::view_compiler::ItemDirective::Trigger { event, txn, params } => {
                                self.item_trigger_metadata(event, txn, params)
                            }
                            crate::view_compiler::ItemDirective::Class { pairs } => {
                                let cls: Vec<String> = pairs
                                    .iter()
                                    .map(|(cls_name, cls_expr)| {
                                        format!("[{cls_name:?}, {cls_expr:?}]")
                                    })
                                    .collect();
                                format!(", cls: [{}]", cls.join(", "))
                            }
                            crate::view_compiler::ItemDirective::Style { name, .. }
                            | crate::view_compiler::ItemDirective::Attr { name, .. } => format!(
                                ", name: {}",
                                serde_json::to_string(name).unwrap_or_else(|_| "\"\"".to_string())
                            ),
                            _ => String::new(),
                        };
                        format!(
                            "{{ marker: {m}, kind: {kind:?}, expr: {expr_json}{extra} }}",
                            expr_json =
                                serde_json::to_string(expr).unwrap_or_else(|_| "\"\"".to_string()),
                            m = ib.marker
                        )
                    })
                    .collect();
                let ibs_js = format!("[{}]", ibs.join(", "));
                let item_eval = self.item_expression_evaluator_js(item_name);
                // Only the bare item key is supported for scalar vectors.
                if key_expr.trim() != item_name {
                    return String::new();
                }
                format!(
                    "(() => {{\n\
                     \x20         const anchor = {el};\n\
                     \x20         if (!anchor) return;\n\
                     \x20         const container = anchor.parentNode;\n\
                     \x20         if (!container) return;\n\
                     \x20         const tagName = anchor.tagName.toLowerCase();\n\
                     \x20         const templateInner = {template_html:?};\n\
                     \x20         anchor.remove();\n\
                     \x20         const itemBindings = {ibs_js};\n\
                     \x20         {item_eval}\n\
                     \x20         const applyItem = (el, item, bindTriggers) => {{ el.__brievItem = item;\n\
                     \x20           for (const ib of itemBindings) {{\n\
                     \x20             const target = ib.marker === 0 ? el : el.querySelector('[data-itm=\"' + ib.marker + '\"]');\n\
                     \x20             if (!target) continue;\n\
                     \x20             if (ib.kind === \"text\") {{\n\
                     \x20               this._setText(target, evalItem(ib.expr, item));\n\
                     \x20             }} else if (ib.kind === \"class\") {{\n\
                     \x20               for (const [clsName, clsExpr] of (ib.cls || [])) {{\n\x20                 target.classList.toggle(clsName, evalItem(clsExpr, item));\n\x20               }}\n\
                     \x20             }} else if (ib.kind === \"style\") target.style.setProperty(ib.name, evalItem(ib.expr, item));\n\
                     \x20             else if (ib.kind === \"attr\") target.setAttribute(ib.name, evalItem(ib.expr, item));\n\
                     \x20             else if (ib.kind === \"show\" || ib.kind === \"when\") {{\n\
                     \x20               target.style.display = evalItem(ib.expr, item) ? \"\" : \"none\";\n\
                     \x20             }} else if (ib.kind === \"trigger\" && bindTriggers) {{\n\
                     \x20               target.addEventListener(ib.event, () => this._txn(ib.txn)(...(ib.params.length ? ib.params.map(p => evalItem(p, el.__brievItem)) : [el.__brievItem]).map((v, i) => this._marshalTxnArg((ib.paramKinds || [])[i], v))));\n\
                     \x20             }}\n\
                     \x20           }}\n\
                     \x20         }};\n\
                     \x20         let rendered = new Map();\n\
                     \x20         this._registerViewEffect({handle}, (value, valPtr, valLen) => {{\n\
                     \x20           if (!valPtr) return;\n\
                     \x20           const dv = new DataView(this._memory.buffer);\n\
                     \x20           const n = Math.min({count}, Math.floor(valLen / {elem_size}));\n\
                     \x20           const seen = new Set();\n\
                     \x20           for (let i = 0; i < n; i++) {{\n\
                     \x20             const item = {slot_reader};\n\
                     \x20             const key = String(item);\n\
                     \x20             seen.add(key);\n\
                     \x20             let el = rendered.get(key);\n\
                     \x20             const isNew = !el;\n\
                     \x20             if (isNew) {{\n\
                     \x20               el = document.createElement(tagName);\n\
                     \x20               el.innerHTML = templateInner;\n\
                     \x20               container.appendChild(el);\n\
                     \x20               rendered.set(key, el);\n\
                     \x20             }}\n\
                     \x20             // Existing keyed nodes still need field updates.\n\
                     \x20             applyItem(el, item, isNew);\n\
                     \x20           }}\n\
                     \x20           for (const [key, el] of rendered) {{\n\
                     \x20             if (!seen.has(key)) {{\n\
                     \x20               el.remove();\n\
                     \x20               rendered.delete(key);\n\
                     \x20             }}\n\
                     \x20           }}\n\
                     \x20         }});\n\
                     \x20       }})();",
                    count = count,
                    elem_size = elem_size,
                    slot_reader = slot_reader,
                    template_html = template_html,
                )
            }
            Directive::Class { pairs } => {
                // 2026-08-11 (housekeeping, Part 2): `b-class="{ 'cls': expr }"`.
                // Each expr is a bounded single-field form (validated at view
                // compile): dynamic pairs register on the root field's handle
                // (evaluated on flush); literal-only pairs apply once at init.
                let mut js =
                    format!("(() => {{\n        const el = {el};\n        if (!el) return;\n");
                for (cls_name, expr) in pairs {
                    match self.bounded_root(expr) {
                        Some((root, None)) if !root.is_empty() => {
                            if let Some(handle) = self.field_handle_for_signal(&root) {
                                let cond = Self::simple_expr_js(expr, "value");
                                js.push_str(&format!(
                                    "        this._registerViewEffect({handle}, (value) => {{\n\
                                      \x20         el.classList.toggle({cls_name:?}, {cond});\n\
                                      \x20       }});\n"
                                ));
                            }
                        }
                        Some((_, Some(_))) => {
                            // Literal-only pair — apply once at init.
                            let cond = Self::simple_expr_js(expr, "");
                            js.push_str(&format!(
                                "        el.classList.toggle({cls_name:?}, {cond});\n"
                            ));
                        }
                        _ => {}
                    }
                }
                js.push_str("      })();");
                js
            }
            Directive::Style { name, value } => {
                // 2026-08-11 (housekeeping, Part 2): `b-style="name: value"`.
                let mut js = format!(
                    "(() => {{\n\
                      \x20         const el = {el};\n\
                      \x20         if (!el) return;\n"
                );
                match self.bounded_root(value) {
                    Some((root, None)) if !root.is_empty() => {
                        if let Some(handle) = self.field_handle_for_signal(&root) {
                            js.push_str(&format!(
                                "        this._registerViewEffect({handle}, (value) => {{\n\
                                  \x20         el.style[{name:?}] = value;\n\
                                  \x20       }});\n"
                            ));
                        }
                    }
                    Some((_, Some(_))) => {
                        let lit = js_literal(value);
                        js.push_str(&format!("        el.style[{name:?}] = {lit};\n"));
                    }
                    _ => {}
                }
                js.push_str("      })();");
                js
            }
            Directive::Attr { name, value } => {
                // 2026-08-11 (housekeeping, Part 2): `b-attr="name: value"`.
                let mut js = format!(
                    "(() => {{\n\
                      \x20         const el = {el};\n\
                      \x20         if (!el) return;\n"
                );
                match self.bounded_root(value) {
                    Some((root, None)) if !root.is_empty() => {
                        if let Some(handle) = self.field_handle_for_signal(&root) {
                            js.push_str(&format!(
                                "        this._registerViewEffect({handle}, (value) => {{\n\
                                  \x20         el.setAttribute({name:?}, value);\n\
                                  \x20       }});\n"
                            ));
                        }
                    }
                    Some((_, Some(_))) => {
                        let lit = js_literal(value);
                        js.push_str(&format!("        el.setAttribute({name:?}, {lit});\n"));
                    }
                    _ => {}
                }
                js.push_str("      })();");
                js
            }
            _ => String::new(),
        }
    }

    /// 2026-08-11 (housekeeping, Part 2): the bounded single-field root of a
    /// view expression (the same forms the view compiler validated). Returns
    /// Some(root) for a field-referencing expr, None for a literal-only one.
    fn bounded_root(&self, expr: &str) -> Option<(String, Option<String>)> {
        let e = expr.trim();
        let is_identifier = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .next()
                    .map_or(false, |c| c.is_alphabetic() || c == '_')
                && s.chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        };
        let is_literal = |s: &str| {
            let s = s.trim();
            s.parse::<f64>().is_ok()
                || s == "true"
                || s == "false"
                || (s.starts_with('\'')
                    && s.len() >= 2
                    && s[1..].find('\'').map_or(false, |i| i == s.len() - 2))
                || (s.starts_with('"')
                    && s.len() >= 2
                    && s[1..].find('"').map_or(false, |i| i == s.len() - 2))
        };
        if is_identifier(e) && !e.contains('.') {
            return Some((e.to_string(), None));
        }
        if let Some(i) = e.find(['=', '!', '<', '>']) {
            let op = if e[i..].starts_with("==") {
                "=="
            } else if e[i..].starts_with("!=") {
                "!="
            } else if e[i..].starts_with("<=") {
                "<="
            } else if e[i..].starts_with(">=") {
                ">="
            } else if e[i..].starts_with('<') {
                "<"
            } else if e[i..].starts_with('>') {
                ">"
            } else {
                return None;
            };
            let (l, r) = (e[..i].trim(), e[i + op.len()..].trim());
            if is_identifier(l) && is_literal(r) {
                return Some((l.to_string(), None));
            }
        }
        if is_literal(e) {
            return Some(("".to_string(), Some(e.to_string())));
        }
        None
    }

    /// 2026-08-11 (housekeeping, Part 2): translate a bounded view expression
    /// to a JS boolean/string expression given the flushed `value` variable
    /// (or an empty string for a literal-only eval). `field` → Boolean(value);
    /// `field <op> literal` → the comparison; a bare literal → its JS value.
    fn simple_expr_js(expr: &str, value_var: &str) -> String {
        let e = expr.trim();
        let is_identifier = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .next()
                    .map_or(false, |c| c.is_alphabetic() || c == '_')
                && s.chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        };
        let is_literal = |s: &str| {
            let s = s.trim();
            s.parse::<f64>().is_ok()
                || s == "true"
                || s == "false"
                || (s.starts_with('\'')
                    && s.len() >= 2
                    && s[1..].find('\'').map_or(false, |i| i == s.len() - 2))
                || (s.starts_with('"')
                    && s.len() >= 2
                    && s[1..].find('"').map_or(false, |i| i == s.len() - 2))
        };
        // 2026-08-12 (2b3): a bare identifier INCLUDING dotted instance slots
        // (`p1.show`, `Counter.0.step`) is a field reference → the flushed
        // value. (`items::Size` projections contain `^` and never reach here.)
        if is_identifier(e) {
            return if value_var.is_empty() {
                "true".to_string()
            } else {
                format!("Boolean({value_var})")
            };
        }
        if let Some(i) = e.find(['=', '!', '<', '>']) {
            let op = if e[i..].starts_with("==") {
                "=="
            } else if e[i..].starts_with("!=") {
                "!="
            } else if e[i..].starts_with("<=") {
                "<="
            } else if e[i..].starts_with(">=") {
                ">="
            } else if e[i..].starts_with('<') {
                "<"
            } else if e[i..].starts_with('>') {
                ">"
            } else {
                return "false".to_string();
            };
            let (l, r) = (e[..i].trim(), e[i + op.len()..].trim());
            if is_identifier(l) && is_literal(r) {
                return format!("{value_var} {op} {}", js_literal(r));
            }
        }
        js_literal(e)
    }

    /// Generate custom imports section for frgn from #Web handlers.
    ///
    /// 2026-07-26: Phase 6 — Type-driven dispatch. For each frgn declaration
    /// using from #Web, emit a JS import stub in the WASM instantiation's
    /// import object. The stub unmarshals each parameter from WASM ABI to JS
    /// value (using GLUE protocol mappings), calls the native function by its
    /// Briev name, then marshals the return value back to WASM ABI.
    ///
    /// No function name matching — the TYPE determines marshalling:
    ///   String       → _readString(ptr) / _writeString(str)
    ///   Int          → raw i32 val
    ///   Float        → raw f64 val
    ///   Bool         → val !== 0
    ///   #Element      → this._handles[handle]
    ///   #CanvasContext → this._handles[handle]
    ///
    /// The user provides the native JS function implementation (as a module
    /// or global). Future GLUE templates for `[web]` will provide standard
    /// browser API wrappers automatically.
    fn generate_imports(&self) -> String {
        let mut out = String::new();
        for fb in &self.frgn_decls {
            // 2026-10-06 (web bridge ABI fix): the import key is the FOREIGN
            // symbol — the wasm import name IS the LLVM symbol (`sig.name` =
            // foreign_name), and the bridge call uses it. Using the Briev name
            // here mismatched every aliased frgn (`frgn log(...) : console_log`).
            let fn_name = fb.foreign_name.clone();
            let param_names = self.frgn_param_names(&fb.inputs);
            let (marshal_in, call_names) = self.frgn_marshal_in(&fb.inputs, &param_names);
            let marshal_out = self.frgn_marshal_out(&fb.success_output);

            // Build the JS stub body: unmarshal params, call native, marshal result
            let mut body = String::new();
            for line in &marshal_in {
                body.push_str(&format!("        {}\n", line));
            }
            // If the function has a non-void return, capture the result
            if fb.success_output.is_empty()
                || matches!(fb.success_output[0].1, crate::ast::Type::Void)
            {
                body.push_str(&format!(
                    "        {}({});\n",
                    fn_name,
                    call_names.join(", ")
                ));
            } else {
                body.push_str(&format!(
                    "        const _result = {}({});\n",
                    fn_name,
                    call_names.join(", "),
                ));
                for line in &marshal_out {
                    body.push_str(&format!("        {}\n", line));
                }
            }

            // 2026-10-06: object-method shorthand is `name: (params) => {}` —
            // `name(params) => {}` is a SYNTAX ERROR. Marshalled locals are
            // `_name` so they never shadow the raw ABI parameter.
            out.push_str(&format!(
                "      {}: ({}) => {{\n{}\n      }},\n",
                fn_name,
                param_names.join(", "),
                body,
            ));
        }
        out
    }

    /// Derive JS parameter names from Briev parameter types.
    /// 2026-07-26: Phase 6 — Type-driven naming so the generated JS is readable.
    fn frgn_param_names(&self, inputs: &[(String, crate::ast::Type)]) -> Vec<String> {
        inputs
            .iter()
            .enumerate()
            .map(|(i, (name, ty))| {
                if !name.is_empty() {
                    name.clone()
                } else {
                    self.param_name_from_type(ty, i)
                }
            })
            .collect()
    }

    /// Generate a JS parameter name based on its Briev type.
    fn param_name_from_type(&self, ty: &crate::ast::Type, idx: usize) -> String {
        match ty {
            crate::ast::Type::Ptr(_) => format!("ptr{}", idx),
            crate::ast::Type::Custom(s) if s == "String" => format!("str{}", idx),
            crate::ast::Type::Custom(s) if s == "Int" => format!("val{}", idx),
            crate::ast::Type::Custom(s) if s == "Float" => format!("f{}", idx),
            crate::ast::Type::Custom(s) if s == "Bool" => format!("b{}", idx),
            crate::ast::Type::Custom(s) if s == "Element" || s == "CanvasContext" => {
                format!("handle{}", idx)
            }
            _ => format!("arg{}", idx),
        }
    }

    /// Generate marshal-in statements and the argument names to call the host
    /// function with. 2026-07-26: Phase 6 — Type-driven. Each parameter that
    /// needs decoding (String → _readString, etc.) becomes a `_name` local so
    /// it never shadows the raw ABI parameter; pass-through types keep `name`.
    /// 2026-10-06: returns `(statements, call_argument_names)`.
    fn frgn_marshal_in(
        &self,
        inputs: &[(String, crate::ast::Type)],
        param_names: &[String],
    ) -> (Vec<String>, Vec<String>) {
        let mut stmts = Vec::new();
        let mut call_names = Vec::new();
        for (i, (_, ty)) in inputs.iter().enumerate() {
            let pn = &param_names[i];
            let local = format!("_{}", pn);
            match ty {
                crate::ast::Type::Custom(s) if s == "String" => {
                    stmts.push(format!("const {} = this._readString({});", local, pn));
                    call_names.push(local);
                }
                crate::ast::Type::Custom(s) if s == "Bool" => {
                    stmts.push(format!("const {} = {} !== 0;", local, pn));
                    call_names.push(local);
                }
                crate::ast::Type::Custom(s) if s == "Element" || s == "CanvasContext" => {
                    stmts.push(format!("const {} = this._handles[{}];", local, pn));
                    call_names.push(local);
                }
                _ => call_names.push(pn.clone()), // Int, Float pass through as-is
            }
        }
        (stmts, call_names)
    }

    /// Generate marshal-out statements: convert JS return value to WASM ABI.
    /// 2026-07-26: Phase 6 — Type-driven. Handles handle registration,
    /// string allocation, etc.
    fn frgn_marshal_out(&self, outputs: &[(String, crate::ast::Type)]) -> Vec<String> {
        let mut stmts = Vec::new();
        if let Some((_, ty)) = outputs.first() {
            match ty {
                crate::ast::Type::Custom(s) if s == "Element" || s == "CanvasContext" => {
                    stmts.push("return this._handles.push(_result) - 1;".to_string());
                }
                crate::ast::Type::Custom(s) if s == "String" => {
                    stmts.push("return this._writeString(_result);".to_string());
                }
                crate::ast::Type::Custom(s) if s == "Bool" => {
                    stmts.push("return _result ? 1 : 0;".to_string());
                }
                // 2026-10-23 (webstack Int ABI): Briev `Int` is i32 on wasm32.
                // Host integers can exceed that (e.g. HTTP status from the
                // browser platform), so normalize through Number/Uint32.
                crate::ast::Type::Custom(s) if s == "Int" => {
                    stmts.push("return Number(_result) >>> 0;".to_string());
                }
                _ if matches!(ty, crate::ast::Type::Void) => {} // void — no return statement
                _ => {
                    stmts.push("return _result;".to_string());
                }
            }
        }
        stmts
    }

    /// Generate the app.d.ts TypeScript declarations.
    /// 2026-07-26: Phase 3 — Declares the WasmDomRuntime class and createApp function.
    fn generate_dts(&self) -> String {
        let txn_methods = self.generate_txn_declarations();

        format!(
            r#"// app.d.ts — Auto-generated TypeScript declarations for {app_name}

export interface WasmDomRuntime {{
  readonly generation: number;
  readonly _instance: WebAssembly.Instance;
  readonly _memory: WebAssembly.Memory;
{txn_methods}}}

export function createApp(wasmBytes: Uint8Array): Promise<WebAssembly.Exports>;
"#,
            app_name = self.state_layout.app_name,
            txn_methods = txn_methods,
        )
    }

    /// Generate TS method declarations for each transaction.
    /// 2026-07-26: Phase 3 — Each Trigger binding maps to a method on the WASM exports.
    fn generate_txn_declarations(&self) -> String {
        let mut seen = std::collections::HashSet::new();
        let mut out = String::new();

        for binding in &self.bindings {
            use crate::view_compiler::Directive;
            if let Directive::Trigger { txn, .. } = &binding.directive {
                if seen.insert(txn.clone()) {
                    out.push_str(&format!("  {}(...args: any[]): any;\n", txn));
                }
            }
        }

        if out.is_empty() {
            out.push_str("  // No transaction bindings declared\n");
        }

        out
    }
}

fn window_trigger_js(event: &str, txn: &str, args: &str) -> String {
    // 2026-12-16 (#294): HTML attribute names are folded to lowercase,
    // while the browser dispatches this lifecycle event with mixed case.
    let event = if event == "domcontentloaded" {
        "DOMContentLoaded"
    } else {
        event
    };
    if matches!(event, "load" | "DOMContentLoaded") {
        return format!(
            "if (lifecycle) this._bindLifecycle({event:?}, () => this._txn({txn:?})({args}), lifecycle);"
        );
    }
    format!("window.addEventListener({event:?}, (event) => this._txn({txn:?})({args}));")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-06 (Phase 3, `.rbv` servable): the page must reference its
    /// emitted sibling artifacts by basename — never the old hardcoded
    /// `app.css` / `dom-shim.mjs`, and never an absolute fetch path.
    #[test]
    fn index_html_references_sibling_artifacts() {
        let html = render_index_html("<div>x</div>", "counter", true, true, None);
        assert!(html.contains("href=\"counter.css\""), "{html}");
        assert!(html.contains("from './counter.mjs'"), "{html}");
        assert!(html.contains("fetch('counter.wasm')"), "{html}");
        assert!(!html.contains("app.css"), "{html}");
        assert!(!html.contains("dom-shim.mjs"), "{html}");
    }

    #[test]
    fn index_html_omits_css_link_without_a_style_block() {
        let html = render_index_html("<div>x</div>", "app", false, true, None);
        assert!(
            !html.contains(".css"),
            "no css link when no <style>: {html}"
        );
        assert!(html.contains("from './app.mjs'"), "{html}");
    }

    #[test]
    fn index_html_reduces_a_path_to_its_basename() {
        let html = render_index_html("<div>x</div>", "/tmp/out/counter", true, true, None);
        assert!(html.contains("fetch('counter.wasm')"), "{html}");
        assert!(!html.contains("/tmp/out/counter.wasm"), "{html}");
    }

    /// 2026-10-06 (web bundling): the default output is ONE self-contained page
    /// — inline CSS, inline shim, inline wasm — with zero external references.
    #[test]
    fn bundle_html_is_self_contained() {
        let shim = "export function createApp(bytes) { return bytes; }\n";
        let html = render_bundle_html(&BundleRender {
            view_html: "<div>x</div>".to_string(),
            stem: "counter".to_string(),
            css: Some("body{color:red}".to_string()),
            shim_src: shim.to_string(),
            wasm_bytes: vec![0, 1, 2, 3, 4],
            page_key: None,
        });
        assert!(html.contains("<style>\nbody{color:red}</style>"), "{html}");
        assert!(html.contains("createApp"), "shim must be inlined");
        assert!(html.contains("atob(\""), "wasm must be inlined as base64");
        assert!(html.contains("<title>counter</title>"), "{html}");
        assert!(!html.contains("href=\""), "no external stylesheet: {html}");
        assert!(!html.contains("src=\""), "no external script: {html}");
        assert!(!html.contains("fetch("), "no fetch: {html}");
        assert!(!html.contains(".wasm"), "no external wasm: {html}");
    }

    /// 2026-10-08 (file-based routing, Part 1b): a declared page key is stamped
    /// on <body> as data-briev-page="<key>" in both the bundle and the split
    /// index; an undeclared page (None) omits the attr entirely.
    #[test]
    fn page_key_is_stamped_on_body_when_declared() {
        let shim = "export function createApp(bytes) { return bytes; }\n";
        let html = render_bundle_html(&BundleRender {
            view_html: "<div>x</div>".to_string(),
            stem: "counter".to_string(),
            css: None,
            shim_src: shim.to_string(),
            wasm_bytes: vec![0],
            page_key: Some("counter".to_string()),
        });
        assert!(
            html.contains("<body data-briev-page=\"counter\">"),
            "bundle stamps key: {html}"
        );

        let idx = render_index_html("<div>x</div>", "about", false, true, Some("about"));
        assert!(
            idx.contains("<body data-briev-page=\"about\">"),
            "index stamps key: {idx}"
        );

        let html_none = render_bundle_html(&BundleRender {
            view_html: "<div>x</div>".to_string(),
            stem: "counter".to_string(),
            css: None,
            shim_src: shim.to_string(),
            wasm_bytes: vec![0],
            page_key: None,
        });
        assert!(
            !html_none.contains("data-briev-page"),
            "no attr when undeclared: {html_none}"
        );
        let idx_none = render_index_html("<div>x</div>", "counter", false, true, None);
        assert!(
            !idx_none.contains("data-briev-page"),
            "no attr when undeclared: {idx_none}"
        );
    }

    #[test]
    fn static_views_keep_markup_and_style_without_bootstrap() {
        let view = "<main><p>Hello</p></main>";
        let split = render_index_html(view, "static", true, false, Some("about"));
        let bundle = render_bundle_html(&BundleRender {
            view_html: view.into(),
            stem: "static".into(),
            css: Some("main { color: red }".into()),
            shim_src: String::new(),
            wasm_bytes: vec![0, 97, 115, 109],
            page_key: Some("about".into()),
        });
        for html in [&split, &bundle] {
            assert!(html.contains(view), "{html}");
            assert!(html.contains("data-briev-page=\"about\""), "{html}");
            assert!(!html.contains("<script"), "{html}");
        }
        assert!(split.contains("static.css"), "{split}");
        assert!(bundle.contains("main { color: red }"), "{bundle}");
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    /// 2026-10-08 (file-based routing, Part 1c): the per-file page.json
    /// manifest carries the declared page key + the sibling asset names, so the
    /// stdlib nav generator can wire cross-page links from provenance alone.
    #[test]
    fn page_manifest_carries_key_and_sibling_assets() {
        let m = render_page_manifest("counter", "/tmp/out/counter");
        assert!(m.contains("\"page\": \"counter\""), "{m}");
        assert!(m.contains("\"html\": \"counter.html\""), "{m}");
        assert!(m.contains("\"wasm\": \"counter.wasm\""), "{m}");
        assert!(m.contains("\"shim\": \"counter.mjs\""), "{m}");
        // basename reduction — the input path's directory must not leak.
        assert!(!m.contains("/tmp/out/"), "{m}");
    }

    fn make_empty_generator() -> GlueWebGenerator {
        GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "test_app".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 16,
                fields: vec![
                    FieldLayout {
                        field_handle: 1,
                        name: "count".to_string(),
                        offset: 4,
                        size: 4,
                        element_size: 4,
                        type_tag: TypeTag::Int,
                    },
                    FieldLayout {
                        field_handle: 2,
                        name: "speed".to_string(),
                        offset: 8,
                        size: 4,
                        element_size: 4,
                        type_tag: TypeTag::Float,
                    },
                    FieldLayout {
                        field_handle: 3,
                        name: "ready".to_string(),
                        offset: 12,
                        size: 1,
                        element_size: 1,
                        type_tag: TypeTag::Bool,
                    },
                ],
            },
            HashMap::new(),
            Vec::new(),
        )
    }

    #[test]
    fn test_generate_produces_output() {
        let g = make_empty_generator();
        let output = g.generate().expect("generate should succeed");
        assert!(
            output.dom_shim.contains("WasmDomRuntime"),
            "dom-shim should contain WasmDomRuntime class"
        );
        assert!(
            output.dts.contains("createApp"),
            "dts should contain createApp function"
        );
    }

    #[test]
    fn test_generate_includes_generation_offset() {
        let g = make_empty_generator();
        let output = g.generate().unwrap();
        assert!(
            output.dom_shim.contains("_generationOffset"),
            "should include generation offset"
        );
        assert!(
            output.dom_shim.contains("generation"),
            "should include generation accessor"
        );
    }

    #[test]
    fn test_generate_with_bindings() {
        let bindings = vec![
            crate::view_compiler::Binding {
                element_id: "counter".to_string(),
                directive: crate::view_compiler::Directive::Text {
                    signal: "count".to_string(),
                },
            },
            crate::view_compiler::Binding {
                element_id: "inc-btn".to_string(),
                directive: crate::view_compiler::Directive::Trigger {
                    event: "click".to_string(),
                    txn: "increment".to_string(),
                    params: vec![],
                    scope: crate::view_compiler::TriggerScope::Element,
                },
            },
        ];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "counter_app".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "count".to_string(),
                    offset: 4,
                    size: 4,
                    element_size: 4,
                    type_tag: TypeTag::Int,
                }],
            },
            HashMap::new(),
            Vec::new(),
        );
        let output = g.generate().expect("generate should succeed");
        assert!(
            output.dom_shim.contains("counter_app"),
            "dom-shim should include app name"
        );
        assert!(
            output.dts.contains("increment"),
            "dts should include transaction method declarations"
        );
        assert!(
            output.dom_shim.contains("_applyFlush"),
            "dom-shim should include flush handler"
        );
        // 2026-08-10: bindings must wire real DOM ops, not placeholders.
        // 2026-08-11 (Phase 2a): bindings register per-field view effects
        // (fanned out by the handle's default applyFn) instead of replacing
        // `_bindingTable[1].applyFn` — the old replacement clobbered earlier
        // bindings when two elements bound the same field.
        assert!(
            output.dom_shim.contains("_registerViewEffect(1,"),
            "text binding must register a view effect on the count field; got:\n{}",
            output.dom_shim
        );
        assert!(
            output
                .dom_shim
                .contains("document.getElementById(\"counter\")"),
            "text binding must target its element; got:\n{}",
            output.dom_shim
        );
        assert!(
            output.dom_shim.contains("this._setText(el, value)"),
            "text binding must set text through the unchanged-text guard; got:\n{}",
            output.dom_shim
        );
        assert!(
            output.dom_shim.contains("addEventListener(\"click\"")
                && output.dom_shim.contains("this._txn(\"increment\")"),
            "trigger binding must wire the event listener; got:\n{}",
            output.dom_shim
        );
    }

    // 2026-10-07 (popstate): a Window-scope trigger binds `window`, not the
    // element — the shim emits `window.addEventListener`, unlike the
    // Element-scope triggers that use `el.addEventListener`.
    #[test]
    fn test_generate_window_scope_trigger() {
        let bindings = vec![crate::view_compiler::Binding {
            element_id: "root".to_string(),
            directive: crate::view_compiler::Directive::Trigger {
                event: "popstate".to_string(),
                txn: "sync_route".to_string(),
                params: vec![],
                scope: crate::view_compiler::TriggerScope::Window,
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "popstate_app".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![],
            },
            HashMap::new(),
            Vec::new(),
        );
        let output = g.generate().expect("generate should succeed");
        assert!(
            output
                .dom_shim
                .contains("window.addEventListener(\"popstate\"")
                && output.dom_shim.contains("this._txn(\"sync_route\")"),
            "window-scope trigger must bind window + fire the txn; got:\n{}",
            output.dom_shim
        );
        // The Element-scope path must NOT have been used for a Window-scope
        // binding (no `getElementById` listener for it).
        assert!(
            !output.dom_shim.contains("const el = document.getElementById(\"root\")\n         if (el) el.addEventListener(\"popstate\""),
            "window-scope binding must not use the element listener; got:\n{}",
            output.dom_shim
        );
    }

    #[test]
    fn test_multiple_bindings_same_field_do_not_clobber() {
        // 2026-08-11 (Phase 2a): two elements reading the same field must BOTH
        // react — the per-handle effect list fans the flush value out instead
        // of the last-emitted override winning.
        let bindings = vec![
            crate::view_compiler::Binding {
                element_id: "a".to_string(),
                directive: crate::view_compiler::Directive::Text {
                    signal: "count".to_string(),
                },
            },
            crate::view_compiler::Binding {
                element_id: "b".to_string(),
                directive: crate::view_compiler::Directive::Text {
                    signal: "count".to_string(),
                },
            },
        ];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "multi".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "count".to_string(),
                    offset: 4,
                    size: 4,
                    element_size: 4,
                    type_tag: TypeTag::Int,
                }],
            },
            HashMap::new(),
            Vec::new(),
        );
        let output = g.generate().expect("generate should succeed");
        let shim = &output.dom_shim;
        let a_regs = shim.matches("_registerViewEffect(1,").count();
        assert_eq!(
            a_regs, 2,
            "both elements must register on handle 1:\n{shim}"
        );
        assert!(
            shim.contains("document.getElementById(\"a\")")
                && shim.contains("document.getElementById(\"b\")"),
            "both elements targeted:\n{shim}"
        );
    }

    #[test]
    fn test_when_binding_emits_mount_unmount_effect() {
        // 2026-08-11 (Phase 2a, SPEC 21.4): `b-when` structurally mounts/
        // unmounts a subtree. The emitted effect must snapshot a template,
        // anchor the position with a comment, and insert/remove on truthiness.
        let bindings = vec![crate::view_compiler::Binding {
            element_id: "panel".to_string(),
            directive: crate::view_compiler::Directive::When {
                expr: "count > 0".to_string(),
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "when_app".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "count".to_string(),
                    offset: 4,
                    size: 4,
                    element_size: 4,
                    type_tag: TypeTag::Int,
                }],
            },
            HashMap::new(),
            Vec::new(),
        );
        let output = g.generate().expect("generate should succeed");
        let shim = &output.dom_shim;
        assert!(
            shim.contains("_registerViewEffect(1,"),
            "when binding must register on the count field:\n{shim}"
        );
        assert!(
            shim.contains("document.getElementById(\"panel\")"),
            "when binding must target its element:\n{shim}"
        );
        assert!(
            shim.contains("template.cloneNode(true)"),
            "remount must clone the template:\n{shim}"
        );
        assert!(
            shim.contains("createComment('b-when')"),
            "unmount must anchor the position:\n{shim}"
        );
        assert!(
            shim.contains("el.remove()"),
            "unmount must detach the element:\n{shim}"
        );
    }

    #[test]
    fn test_bind_binding_emits_type_driven_input_wiring() {
        // 2026-08-11 (Phase 2a2, SPEC 21.4): b-bind:value routes the input
        // event to the resolved writer transaction, marshalling the value by
        // the transaction's parameter type (String → _writeString, Number →
        // Number(...), Bool → checkbox).
        let mk = |target: &str, kind: ParamKind| {
            let bindings = vec![crate::view_compiler::Binding {
                element_id: "fld".to_string(),
                directive: crate::view_compiler::Directive::Bind {
                    target: target.to_string(),
                },
            }];
            let mut routes = std::collections::HashMap::new();
            routes.insert(
                target.to_string(),
                BindRoute {
                    txn: "set_field".to_string(),
                    param_kind: kind,
                },
            );
            let g = GlueWebGenerator::new(
                Vec::new(),
                bindings,
                StateLayout {
                    app_name: "bind_app".to_string(),
                    generation_offset: 0,
                    flush_buffer_offset: 64,
                    max_flush_entries: 8,
                    fields: vec![],
                },
                HashMap::new(),
                Vec::new(),
            )
            .with_bind_routes(routes);
            g.generate().expect("generate should succeed").dom_shim
        };
        let shim_str = mk("name", ParamKind::String);
        assert!(
            shim_str.contains("_writeString(el.value)") && shim_str.contains("set_field"),
            "String bind must write via _writeString:\n{shim_str}"
        );
        let shim_num = mk("count", ParamKind::Number);
        assert!(
            shim_num.contains("Number(el.value)"),
            "Int/Float bind must marshal Number(...):\n{shim_num}"
        );
        let shim_bool = mk("flag", ParamKind::Bool);
        assert!(
            shim_bool.contains("el.checked"),
            "Bool bind must read checkbox:\n{shim_bool}"
        );
    }

    #[test]
    fn test_empty_bindings() {
        let g = make_empty_generator();
        let output = g.generate().unwrap();
        assert!(
            output.dom_shim.contains("createApp"),
            "should still produce createApp with empty bindings"
        );
    }

    #[test]
    fn test_class_style_attr_emission() {
        // 2026-08-11 (housekeeping, Part 2): global (non-each) b-class/
        // b-style/b-attr were DEAD (fell to `_ => ""`). Now they register on
        // the root field's handle (dynamic) or apply once at init (literal).
        use crate::view_compiler::{Binding, Directive};
        let field = || FieldLayout {
            field_handle: 1,
            name: "dark_mode".to_string(),
            offset: 4,
            size: 1,
            element_size: 1,
            type_tag: TypeTag::Bool,
        };
        let bindings = vec![
            Binding {
                element_id: "d1".to_string(),
                directive: Directive::Class {
                    pairs: vec![("active".to_string(), "dark_mode == true".to_string())],
                },
            },
            Binding {
                element_id: "d2".to_string(),
                directive: Directive::Style {
                    name: "background".to_string(),
                    value: "dark_mode".to_string(),
                },
            },
            Binding {
                element_id: "d3".to_string(),
                directive: Directive::Attr {
                    name: "data-mode".to_string(),
                    value: "'dark'".to_string(),
                },
            },
        ];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "csd".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![field()],
            },
            HashMap::new(),
            Vec::new(),
        );
        let output = g.generate().expect("generate should succeed");
        let shim = &output.dom_shim;
        assert!(
            shim.contains("el.classList.toggle(\"active\", value == true)"),
            "class comparison registers on the field:\n{shim}"
        );
        assert!(
            shim.contains("el.style[\"background\"] = value"),
            "style field ref registers on the field:\n{shim}"
        );
        assert!(
            shim.contains("el.setAttribute(\"data-mode\", \"dark\")"),
            "literal attr applies once at init:\n{shim}"
        );
    }

    #[test]
    fn test_each_binding_emits_vector_renderer() {
        // 2026-08-11 (Phase 2a3): b-each over a vector state field renders one
        // template clone per slot, reconciled by key. The iterable field is an
        // [N x i64] vector — count derives from the layout size (16 bytes → 2
        // items).
        use crate::view_compiler::{Binding, Directive, ItemBinding, ItemDirective};
        let bindings = vec![Binding {
            element_id: "lst".to_string(),
            directive: Directive::Each {
                iterable: "items".to_string(),
                item_name: "item".to_string(),
                template_html: r#"<span data-itm="1">x</span>"#.to_string(),
                container_id: "lst".to_string(),
                item_bindings: vec![
                    ItemBinding {
                        marker: 0,
                        directive: ItemDirective::Trigger {
                            event: "click".to_string(),
                            txn: "select_item".to_string(),
                            params: vec!["item".to_string()],
                        },
                    },
                    ItemBinding {
                        marker: 1,
                        directive: ItemDirective::Text {
                            signal: "item".to_string(),
                        },
                    },
                ],
                key_expr: "item".to_string(),
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "each_app".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "items".to_string(),
                    offset: 4,
                    size: 16,
                    element_size: 8,
                    type_tag: TypeTag::Int,
                }],
            },
            HashMap::new(),
            Vec::new(),
        );
        let output = g.generate().expect("generate should succeed");
        let shim = &output.dom_shim;
        assert!(
            shim.contains("_registerViewEffect(1,"),
            "each must register on the items field:\n{shim}"
        );
        assert!(
            shim.contains("document.createElement(tagName)")
                && shim.contains("el.innerHTML = templateInner"),
            "each must build a fresh clone per item:\n{shim}"
        );
        assert!(
            shim.contains("getBigInt64(valPtr + i * 8"),
            "each must read i64 slots from WASM:\n{shim}"
        );
        assert!(
            shim.contains("txn: \"select_item\"")
                && shim.contains("params: [\"item\"]")
                && shim.contains("ib.params.length ? ib.params.map"),
            "item trigger must call the txn with its declared params:\n{shim}"
        );
        assert!(
            shim.contains("data-itm=\\\""),
            "marker-1 inner elements resolved in the clone:\n{shim}"
        );
        assert!(
            shim.contains("applyItem(el, item, isNew);"),
            "existing keyed rows must refresh fields:\n{shim}"
        );
        assert!(
            shim.contains("ib.kind === \"trigger\" && bindTriggers"),
            "item triggers must bind only on creation:\n{shim}"
        );
    }

    #[test]
    fn test_item_trigger_string_parameter_marshals_through_wasm_pointer_abi() {
        use crate::view_compiler::{Binding, Directive, ItemBinding, ItemDirective};
        let bindings = vec![Binding {
            element_id: "rows".to_string(),
            directive: Directive::Each {
                iterable: "rows".to_string(),
                item_name: "row".to_string(),
                template_html: r#"<button data-itm="1" b-text="row.id">x</button>"#.to_string(),
                container_id: "rows".to_string(),
                item_bindings: vec![ItemBinding {
                    marker: 1,
                    directive: ItemDirective::Trigger {
                        event: "click".to_string(),
                        txn: "pickText".to_string(),
                        params: vec!["row.id".to_string()],
                    },
                }],
                key_expr: "row.id".to_string(),
            },
        }];
        let mut params = HashMap::new();
        params.insert("pickText".to_string(), vec![ParamKind::String]);
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "each_string_trigger".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "rows".to_string(),
                    offset: 4,
                    size: 8,
                    element_size: 8,
                    type_tag: TypeTag::Int,
                }],
            },
            HashMap::new(),
            Vec::new(),
        )
        .with_collection_iterables(HashSet::from(["rows".to_string()]))
        .with_transaction_param_kinds(params);
        let shim = g.generate().expect("generate should succeed").dom_shim;
        assert!(
            shim.contains("paramKinds: [\"string\"]"),
            "item trigger must carry the String signature category: {shim}"
        );
        assert!(
            shim.contains("_marshalTxnArg((ib.paramKinds || [])[i], v)"),
            "item trigger must marshal every evaluated argument: {shim}"
        );
        assert!(
            shim.contains("if (kind === \"string\") return this._writeString"),
            "String arguments must become wasm string pointers: {shim}"
        );
    }

    #[test]
    fn test_visibility_conjunction_binds_every_referenced_field_and_negates() {
        use crate::view_compiler::{Binding, Directive};
        let bindings = vec![
            Binding {
                element_id: "negated".to_string(),
                directive: Directive::Show {
                    expr: "!flag".to_string(),
                },
            },
            Binding {
                element_id: "conj".to_string(),
                directive: Directive::Hide {
                    expr: "flag && other".to_string(),
                },
            },
        ];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "visibility_conjunction".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![
                    FieldLayout {
                        field_handle: 1,
                        name: "flag".to_string(),
                        offset: 4,
                        size: 1,
                        element_size: 1,
                        type_tag: TypeTag::Bool,
                    },
                    FieldLayout {
                        field_handle: 2,
                        name: "other".to_string(),
                        offset: 8,
                        size: 1,
                        element_size: 1,
                        type_tag: TypeTag::Bool,
                    },
                ],
            },
            HashMap::new(),
            Vec::new(),
        );
        let shim = g.generate().expect("generate should succeed").dom_shim;
        assert!(
            shim.contains(
                "_registerViewEffect(1, (value) => { __briev_v0 = value; applyVisibility(); })"
            ),
            "negated b-show must register on its field: {shim}"
        );
        assert!(
            shim.contains(
                "_registerViewEffect(1, (value) => { __briev_v0 = value; applyVisibility(); })"
            ) && shim.contains(
                "_registerViewEffect(2, (value) => { __briev_v1 = value; applyVisibility(); })"
            ),
            "conjunction must register effects on BOTH fields: {shim}"
        );
        assert!(
            shim.contains("el.style.display = (false ? !(!(Boolean(__briev_v0))) : (!(Boolean(__briev_v0)))) ? '' : 'none';"),
            "negated b-show must evaluate !Boolean(value): {shim}"
        );
        assert!(
            shim.contains("el.style.display = (true ? !((Boolean(__briev_v0) && Boolean(__briev_v1))) : ((Boolean(__briev_v0) && Boolean(__briev_v1)))) ? '' : 'none';"),
            "b-hide conjunction must invert the full conjunction: {shim}"
        );
    }

    #[test]
    fn test_global_class_targets_the_element_not_a_placeholder() {
        use crate::view_compiler::{Binding, Directive};
        let bindings = vec![Binding {
            element_id: "status".to_string(),
            directive: Directive::Class {
                pairs: vec![("active".to_string(), "count == 1".to_string())],
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "count".into(),
                    offset: 4,
                    size: 4,
                    element_size: 4,
                    type_tag: TypeTag::Int,
                }],
            },
            HashMap::new(),
            Vec::new(),
        );
        let shim = g.generate().expect("generate should succeed").dom_shim;
        assert!(
            shim.contains("document.getElementById(\"status\")"),
            "{shim}"
        );
        assert!(!shim.contains("const el = {el};"), "{shim}");
    }

    #[test]
    fn test_static_trigger_arguments_have_no_leading_comma() {
        use crate::view_compiler::{Binding, Directive, TriggerScope};
        let bindings = vec![Binding {
            element_id: "stars".to_string(),
            directive: Directive::Trigger {
                event: "click".to_string(),
                txn: "select_stars".to_string(),
                params: vec![("value".to_string(), "1".to_string())],
                scope: TriggerScope::Element,
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            Vec::new(),
        );
        let shim = g.generate().expect("generate should succeed").dom_shim;
        assert!(shim.contains("this._txn(\"select_stars\")(1)"), "{shim}");
        assert!(!shim.contains("this._txn(\"select_stars\")(, 1)"), "{shim}");
        assert!(shim.contains("_setText(element, value)"), "{shim}");
    }

    #[test]
    fn test_b_show_uses_truthy_display_expression() {
        use crate::view_compiler::{Binding, Directive};
        let bindings = vec![Binding {
            element_id: "status".to_string(),
            directive: Directive::Show {
                expr: "count > 0".to_string(),
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "show_app".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "count".to_string(),
                    offset: 4,
                    size: 4,
                    element_size: 4,
                    type_tag: TypeTag::Int,
                }],
            },
            HashMap::new(),
            Vec::new(),
        );
        let shim = g.generate().expect("generate should succeed").dom_shim;
        assert!(
            shim.contains("? '' : 'none'"),
            "b-show must show on truth: {shim}"
        );
        assert!(
            !shim.contains("? 'none' : ''"),
            "b-show must not invert visibility: {shim}"
        );
    }

    #[test]
    fn test_each_string_items_decode_utf8_and_reappend_in_order() {
        use crate::view_compiler::{Binding, Directive, ItemBinding, ItemDirective};
        let bindings = vec![Binding {
            element_id: "lst".to_string(),
            directive: Directive::Each {
                iterable: "items".to_string(),
                item_name: "item".to_string(),
                template_html: r#"<span data-itm="1">x</span>"#.to_string(),
                container_id: "lst".to_string(),
                item_bindings: vec![ItemBinding {
                    marker: 1,
                    directive: ItemDirective::Text {
                        signal: "item".to_string(),
                    },
                }],
                key_expr: "item".to_string(),
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "each_strings".to_string(),
                generation_offset: 0,
                flush_buffer_offset: 64,
                max_flush_entries: 8,
                fields: vec![FieldLayout {
                    field_handle: 1,
                    name: "items".to_string(),
                    offset: 4,
                    size: 16,
                    element_size: 8,
                    type_tag: TypeTag::String,
                }],
            },
            HashMap::new(),
            Vec::new(),
        )
        .with_collection_iterables(HashSet::from(["items".to_string()]))
        .with_collection_string_iterables(HashSet::from(["items".to_string()]));
        let shim = g.generate().expect("generate should succeed").dom_shim;
        assert!(shim.contains("new TextDecoder().decode(__bytes)"), "{shim}");
        assert!(
            shim.contains("if (token === \"item\") return item;"),
            "{shim}"
        );
        assert!(
            shim.contains("container.insertBefore(el2, cursor);"),
            "{shim}"
        );
        assert!(shim.contains("const isNew = !el2;"), "{shim}");
        assert!(!shim.contains("String.fromCharCode(...__bytes)"), "{shim}");
    }

    #[test]
    fn test_type_aware_flush_decode() {
        // 2026-08-10: _makeBinding must store a type-aware decode — Int reads
        // the slot as i32, Float as f64, Bool as i8, String dereferences the
        // stored pointer. The old _applyFlush TextDecoded every value.
        let g = make_empty_generator();
        let output = g.generate().unwrap();
        let shim = &output.dom_shim;
        assert!(
            shim.contains("typeTag === 1") && shim.contains("getFloat64(Number(valPtr), true)"),
            "Float decode must be emitted; got:\n{shim}"
        );
        assert!(
            shim.contains("typeTag === 2") && shim.contains("getUint8(Number(valPtr), true)"),
            "Bool decode must be emitted; got:\n{shim}"
        );
        assert!(
            shim.contains("typeTag === 3") && shim.contains("_readString(strPtr)"),
            "String decode must dereference the slot pointer; got:\n{shim}"
        );
        assert!(
            shim.contains("getInt32(Number(valPtr), true)"),
            "Int decode must be emitted; got:\n{shim}"
        );
        assert!(
            shim.contains("const records = new Array(count);")
                && shim.contains("for (const record of records)")
                && shim.contains(
                    "binding.decode ? binding.decode(record.valPtr, record.valLen) : null"
                ),
            "_applyFlush must snapshot records, then decode type-aware; got:\n{shim}"
        );
        assert!(
            !shim.contains("valLen > 0\n          ? new TextDecoder()"),
            "blind TextDecoder path must be gone; got:\n{shim}"
        );
    }

    #[test]
    fn test_state_layout_roundtrip() {
        let g = make_empty_generator();
        let output = g.generate().unwrap();
        // Verify the flush buffer config appears in the output
        assert!(
            output.dom_shim.contains("_maxFlushEntries"),
            "should include max flush entries"
        );
        assert!(
            output.dom_shim.contains("_flushBufferOffset"),
            "should include flush buffer offset"
        );
    }

    // ── Phase 6: frgn from #Web import stubs (type-driven) ─────

    /// Helper: create a frgn from #Web with given param and return types.
    /// 2026-07-26: Phase 6 — Type-driven testing: no name matching.
    fn make_web_frgn(
        name: &str,
        inputs: Vec<(String, crate::ast::Type)>,
        outputs: Vec<(String, crate::ast::Type)>,
    ) -> crate::ast::top::ForeignBinding {
        let mut fb = crate::ast::ForeignBinding::new(
            name.to_string(),
            None,
            crate::ast::FromSpec::Protocol("#Web".to_string()),
            crate::ast::ForeignTarget::Native,
        );
        fb.inputs = inputs;
        fb.success_output = outputs;
        fb
    }

    #[test]
    fn lifecycle_replay_observes_seeded_state_and_installed_listeners() {
        let mut generator = make_empty_generator();
        let (bindings, _, diagnostics) = crate::view_compiler::ViewCompiler::new().compile(
            r#"<div id="root" b-window:load="load" b-window:DOMContentLoaded="dom" b-window:response="response"></div>"#,
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(bindings.len(), 3);
        generator.bindings = bindings;
        let shim = generator.generate().unwrap().dom_shim;
        let script = format!(
            "{shim}\n{}",
            r#"
import assert from 'node:assert/strict';
for (const [ready, duringBoot] of [['loading', false], ['loading', true], ['complete', false]]) {
    globalThis.window = new EventTarget();
    globalThis.document = { readyState: ready };
    const seen = [];
    let request = 0;
    WebAssembly.instantiate = async () => ({ instance: { exports: {
        memory: new WebAssembly.Memory({ initial: 1 }),
        state_layout: () => 0,
        __web_boot: () => {
            if (duringBoot) window.dispatchEvent(new Event('load'));
            request = 10;
        },
        load: () => {
            assert.equal(request, 10);
            request = 42;
            window.dispatchEvent(new Event('response'));
            seen.push('load');
        },
        dom: () => { assert.notEqual(request, 0); seen.push('dom'); },
        response: () => { assert.equal(request, 42); seen.push('response'); },
    } } });
    await createApp(new Uint8Array());
    if (ready === 'loading') {
        assert.deepEqual(seen, duringBoot ? ['response', 'load'] : []);
        window.dispatchEvent(new Event('DOMContentLoaded'));
        window.dispatchEvent(new Event('load'));
    }
    assert.equal(request, 42);
    assert.deepEqual([...seen].sort(), ['dom', 'load', 'response']);
    window.dispatchEvent(new Event('load'));
    window.dispatchEvent(new Event('DOMContentLoaded'));
    assert.equal(seen.length, 3);
}
"#
        );
        let output = std::process::Command::new("node")
            .args(["--input-type=module", "--eval", &script])
            .output()
            .expect("Node is required to exercise the generated browser shim");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn web_host_fetch_shim_provides_malloc_and_missed_readiness() {
        // lib/std/web/fetch.bv declares a host-module path; string-returning
        // host calls require wasm malloc, and async shim boot can miss `load`.
        let mut frgn = make_web_frgn(
            "fetch_url",
            vec![("url".to_string(), crate::ast::Type::string())],
            vec![("body".to_string(), crate::ast::Type::string())],
        );
        frgn.from = crate::ast::FromSpec::Literal(std::path::PathBuf::from("glue/web/web.js"));
        let bindings = vec![crate::view_compiler::Binding {
            element_id: "load-trigger".to_string(),
            directive: crate::view_compiler::Directive::Trigger {
                event: "load".to_string(),
                txn: "refresh".to_string(),
                params: vec![],
                scope: crate::view_compiler::TriggerScope::Window,
            },
        }];
        let g = GlueWebGenerator::new(
            Vec::new(),
            bindings,
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let out = g.generate().unwrap();
        assert!(
            out.dom_shim.contains("class WebHeap"),
            "browser heap runtime missing:\n{}",
            out.dom_shim
        );
        assert!(
            out.dom_shim.contains("...this._heap"),
            "wasm32 heap imports missing:\n{}",
            out.dom_shim
        );
        assert!(
            out.dom_shim.contains("return this._heap.malloc(size)"),
            "host static allocation is not heap-owned:\n{}",
            out.dom_shim
        );
        assert!(
            out.dom_shim.contains("document.readyState"),
            "missed readiness-event recovery missing:\n{}",
            out.dom_shim
        );
    }

    #[test]
    fn test_frgn_string_param_uses_read_string() {
        // frgn foo(msg: String) from #Web
        let frgn = make_web_frgn(
            "foo",
            vec![("msg".to_string(), crate::ast::Type::string())],
            vec![],
        );
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let out = g.generate().unwrap();
        assert!(
            out.dom_shim.contains("_readString"),
            "String param should generate _readString call"
        );
        assert!(
            !out.dom_shim.contains("document.createElement"),
            "no DOM-specific names should appear in the compiler"
        );
    }

    /// 2026-10-06: the generated `#Web` frgn stub must be VALID JS — an object
    /// property `name: (params) => {}` (the old `name(params) => {}` was a
    /// syntax error) with the decoded local `_name` (the old code shadowed the
    /// parameter: `const msg = this._readString(msg)`).
    #[test]
    fn web_frgn_stub_is_valid_js_syntax() {
        let frgn = make_web_frgn(
            "foo",
            vec![("msg".to_string(), crate::ast::Type::string())],
            vec![],
        );
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let shim = g.generate().unwrap().dom_shim;
        assert!(
            shim.contains("foo: (msg) =>"),
            "object property syntax required: {shim}"
        );
        assert!(
            !shim.contains("foo(msg) =>"),
            "old invalid syntax must be gone: {shim}"
        );
        assert!(
            shim.contains("const _msg = this._readString(msg);"),
            "no shadowing: {shim}"
        );
        assert!(
            shim.contains("foo(_msg);"),
            "call the host with the decoded local: {shim}"
        );
    }

    #[test]
    fn host_fns_are_emitted_at_module_scope() {
        // 2026-10-06 (web host-JS shipping): a `#Web` frgn stub calls its host
        // function by name, so the shim must define it at module scope, before
        // the class.
        let mut hf = HashMap::new();
        hf.insert("log".to_string(), "(msg) => console.log(msg)".to_string());
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            Vec::new(),
        )
        .with_host_fns(hf);
        let shim = g.generate().unwrap().dom_shim;
        let fn_pos = shim
            .find("const log = (msg) => console.log(msg);")
            .unwrap_or_else(|| panic!("host fn missing: {shim}"));
        let class_pos = shim.find("export class").expect("class present");
        assert!(
            fn_pos < class_pos,
            "host fns must be module-scope (before the class)"
        );
    }

    #[test]
    fn test_frgn_element_creates_handle() {
        // frgn make_widget() -> Element from #Web
        let frgn = make_web_frgn(
            "make_widget",
            vec![],
            vec![(
                "result".to_string(),
                crate::ast::Type::Custom("Element".to_string()),
            )],
        );
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let out = g.generate().unwrap();
        assert!(
            out.dom_shim.contains("_handles.push"),
            "Element return should register in handle table"
        );
    }

    #[test]
    fn test_frgn_bool_returns_01() {
        // frgn is_ready() -> Bool from #Web
        let frgn = make_web_frgn(
            "is_ready",
            vec![],
            vec![("result".to_string(), crate::ast::Type::bool_())],
        );
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let out = g.generate().unwrap();
        assert!(
            out.dom_shim.contains("? 1 : 0"),
            "Bool return should marshal to 1/0"
        );
    }

    #[test]
    fn test_frgn_int_float_raw_params() {
        // frgn compute(a: Int, b: Float) from #Web
        let frgn = make_web_frgn(
            "compute",
            vec![
                ("a".to_string(), crate::ast::Type::int()),
                ("b".to_string(), crate::ast::Type::float()),
            ],
            vec![],
        );
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let out = g.generate().unwrap();
        // Find the compute() stub — it starts with "compute: (" (inside _buildImports return)
        let stub_start = out.dom_shim.find("compute(").unwrap_or(0);
        let stub_end = out.dom_shim[stub_start..]
            .find("},")
            .map(|e| stub_start + e + 2)
            .unwrap_or(out.dom_shim.len());
        let stub_body = &out.dom_shim[stub_start..stub_end];
        assert!(
            !stub_body.contains("_readString"),
            "Int/Float params should NOT generate _readString in the frgn stub body"
        );
        assert!(
            out.dom_shim.contains("compute"),
            "should include the frgn name"
        );
    }

    #[test]
    fn test_frgn_without_frgn_skips_imports() {
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![],
        );
        let out = g.generate().unwrap();
        // No frgns — import section should still be valid (empty)
        assert!(
            out.dom_shim.contains("_buildImports"),
            "should still create _buildImports method"
        );
        assert!(
            out.dom_shim.contains("__web_flush_state"),
            "should still include __web_flush_state"
        );
    }

    #[test]
    fn test_frgn_string_return_uses_write_string() {
        // frgn get_data() -> String from #Web
        let frgn = make_web_frgn(
            "get_data",
            vec![],
            vec![("result".to_string(), crate::ast::Type::string())],
        );
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let out = g.generate().unwrap();
        assert!(
            out.dom_shim.contains("_writeString"),
            "String return should generate _writeString call"
        );
    }

    #[test]
    fn test_frgn_mixed_params() {
        // frgn update(elem: Element, msg: String, count: Int) from #Web
        let frgn = make_web_frgn(
            "update",
            vec![
                (
                    "elem".to_string(),
                    crate::ast::Type::Custom("Element".to_string()),
                ),
                ("msg".to_string(), crate::ast::Type::string()),
                ("count".to_string(), crate::ast::Type::int()),
            ],
            vec![],
        );
        let g = GlueWebGenerator::new(
            Vec::new(),
            Vec::new(),
            StateLayout {
                app_name: "t".into(),
                generation_offset: 0,
                flush_buffer_offset: 0,
                max_flush_entries: 0,
                fields: vec![],
            },
            HashMap::new(),
            vec![frgn],
        );
        let out = g.generate().unwrap();
        assert!(
            out.dom_shim.contains("_handles["),
            "Element param should use handle lookup"
        );
        assert!(
            out.dom_shim.contains("_readString"),
            "String param should use _readString"
        );
        // count: Int passes through as raw value — no _readString in the stub body
        let stub_start = out.dom_shim.find("update: (").unwrap_or(0);
        let stub_end = out.dom_shim[stub_start..]
            .find("},")
            .map(|e| stub_start + e + 2)
            .unwrap_or(out.dom_shim.len());
        let stub_body = &out.dom_shim[stub_start..stub_end];
        let readstring_count = stub_body.matches("_readString").count();
        assert_eq!(
            readstring_count, 1,
            "only one _readString in the update() stub (for String param, not Int); got {}",
            readstring_count
        );
    }
}
