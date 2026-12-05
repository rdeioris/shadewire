//! Shadewire compiled to WebAssembly, for a page that imports it lazily: a MaterialX document, a Blender material
//! graph or an MDL module in; WGSL with its reflection (the host contract included) out.
//!
//! ```js
//! const shadewire = await import("./pkg/shadewire_wasm.js");
//! await shadewire.default(); // fetches and instantiates shadewire_wasm_bg.wasm
//! const out = shadewire.compile_mtlx(text, JSON.stringify({ location: "brass.mtlx" }));
//! const reflection = JSON.parse(out.reflection);
//! ```
//!
//! Options are a JSON object (or an empty string for the defaults); see [`Options`].

use std::collections::BTreeMap;

use serde::Deserialize;
use shadewire::shader::CompileOptions;
use shadewire_nodes::{IrOptions, MaterialIr};
use wasm_bindgen::prelude::*;

/// What a compile takes, every member optional.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// For [`compile`]: "mtlx" (the default), "blender" or "mdl".
    pub format: Option<String>,
    /// The material to compile; `None` for the document's only one.
    pub material: Option<String>,
    /// The document's location: errors cite it, MaterialX includes and MDL imports resolve against it.
    pub location: Option<String>,
    /// What the document reads besides itself; nothing is fetched. MaterialX: the `xi:include`d documents by
    /// `href`. MDL: the imported modules by absolute name (`::studio::paint`, or `studio::paint`).
    pub includes: BTreeMap<String, String>,
    /// The surface models the host accepts (`IrOptions::models`).
    pub models: Option<Vec<String>>,
    pub working_colorspace: Option<String>,
    pub values_as_uniforms: Option<bool>,
    pub max_nodes: Option<usize>,
    pub distill: Option<bool>,
    pub group: Option<u32>,
    pub first_binding: Option<u32>,
    pub reserve_uniform_binding: Option<bool>,
    pub flip_v: Option<bool>,
    pub optimize: Option<bool>,
    pub implicit_derivatives: Option<bool>,
    pub host_derivatives: Option<bool>,
}

impl Options {
    pub fn parse(json: &str) -> Result<Options, String> {
        if json.trim().is_empty() {
            return Ok(Options::default());
        }
        serde_json::from_str(json).map_err(|e| format!("options: {e}"))
    }

    fn ir(&self) -> IrOptions {
        let mut o = match &self.models {
            Some(models) => IrOptions::with_models(&models.iter().map(String::as_str).collect::<Vec<_>>()),
            None => IrOptions::default(),
        };
        if let Some(c) = &self.working_colorspace {
            o.working_colorspace = c.clone();
        }
        o.values_as_uniforms = self.values_as_uniforms.unwrap_or(o.values_as_uniforms);
        o.max_nodes = self.max_nodes.or(o.max_nodes);
        o.distill = self.distill.unwrap_or(o.distill);
        o
    }

    fn compile(&self) -> CompileOptions {
        let d = CompileOptions::default();
        CompileOptions {
            group: self.group.unwrap_or(d.group),
            first_binding: self.first_binding.unwrap_or(d.first_binding),
            reserve_uniform_binding: self.reserve_uniform_binding.unwrap_or(d.reserve_uniform_binding),
            flip_v: self.flip_v.unwrap_or(d.flip_v),
            optimize: self.optimize.unwrap_or(d.optimize),
            implicit_derivatives: self.implicit_derivatives.unwrap_or(d.implicit_derivatives),
            host_derivatives: self.host_derivatives.unwrap_or(d.host_derivatives),
            ..d
        }
    }
}

/// A compiled material.
#[wasm_bindgen]
#[derive(Clone, Debug)]
pub struct Compiled {
    code: String,
    opacity_code: String,
    reflection: String,
    warnings: Vec<String>,
}

#[wasm_bindgen]
impl Compiled {
    /// The WGSL: the model struct, resources, `shadewire_eval_surface()`, `shadewire_eval_opacity()` and
    /// `shadewire_eval_coverage()`, calling the `shadewire_host_*` functions the host defines.
    #[wasm_bindgen(getter)]
    pub fn code(&self) -> String {
        self.code.clone()
    }

    /// The WGSL a depth, pick or shadow pass compiles instead: `shadewire_eval_opacity()` and
    /// `shadewire_eval_coverage()` alone, calling only `contract.opacity_module.host_functions`.
    #[wasm_bindgen(getter)]
    pub fn opacity_code(&self) -> String {
        self.opacity_code.clone()
    }

    /// The reflection as JSON, its `contract` member included.
    #[wasm_bindgen(getter)]
    pub fn reflection(&self) -> String {
        self.reflection.clone()
    }

    /// What the front end approximated or dropped.
    #[wasm_bindgen(getter)]
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }
}

/// The WGSL and reflection of `ir`.
fn compile_ir(ir: MaterialIr, options: &Options) -> Result<Compiled, String> {
    let out = shadewire_wgsl::compile(&ir.dag, &ir.source, &options.compile()).map_err(|e| e.to_string())?;
    let reflection = serde_json::to_string(&out.reflection).map_err(|e| e.to_string())?;
    let opacity_code = out.opacity_code.unwrap_or_default();
    Ok(Compiled { code: out.code, opacity_code, reflection, warnings: ir.warnings })
}

/// A MaterialX document to WGSL. Includes resolve against `options.includes`.
pub fn mtlx(text: &str, options: &Options) -> Result<Compiled, String> {
    let includes = options.includes.clone();
    let resolver = shadewire_mtlx::Resolver::new(move |_base, href| match includes.get(href) {
        Some(text) => Ok(shadewire_mtlx::Resolved { location: href.to_string(), text: text.clone() }),
        None => Err(format!("{href} is not among the includes given")),
    });
    let ir =
        shadewire_mtlx::to_ir(text, options.location.as_deref(), options.material.as_deref(), &options.ir(), &resolver)
            .map_err(|e| e.to_string())?;
    compile_ir(ir, options)
}

/// A Blender material graph (the JSON the Blender extension exports) to WGSL.
pub fn blender(text: &str, options: &Options) -> Result<Compiled, String> {
    let ir = shadewire_blender::to_ir(text, options.material.as_deref(), &options.ir()).map_err(|e| e.to_string())?;
    compile_ir(ir, options)
}

/// An MDL module's material to WGSL, distilled to `open_pbr_surface` unless `options` says otherwise. The standard
/// modules and `::base` are built in; others come from `options.includes`, by absolute module name.
pub fn mdl(text: &str, options: &Options) -> Result<Compiled, String> {
    let mut ir_options = options.ir();
    if options.distill.is_none() && options.models.is_none() {
        ir_options.distill = true;
    }
    let resolver = shadewire_mdl::Resolver::in_memory(options.includes.clone());
    let ir =
        shadewire_mdl::to_ir(text, options.location.as_deref(), options.material.as_deref(), &ir_options, &resolver)
            .map_err(|e| e.to_string())?;
    compile_ir(ir, options)
}

fn js(result: Result<Compiled, String>) -> Result<Compiled, JsError> {
    result.map_err(|e| JsError::new(&e))
}

/// `text` in the `format` the options name ("mtlx" when absent, "blender", "mdl") to WGSL and reflection.
pub fn any(text: &str, options: &Options) -> Result<Compiled, String> {
    match options.format.as_deref().unwrap_or("mtlx") {
        "mtlx" => mtlx(text, options),
        "blender" => blender(text, options),
        "mdl" => mdl(text, options),
        other => Err(format!("options: unknown format {other:?} (mtlx, blender or mdl)")),
    }
}

/// `text` in the `format` `options` names to WGSL and reflection; `options` is JSON (see the crate docs), or "".
#[wasm_bindgen]
pub fn compile(text: &str, options: &str) -> Result<Compiled, JsError> {
    js(Options::parse(options).and_then(|o| any(text, &o)))
}

/// A MaterialX document to WGSL and reflection; `options` is JSON (see the crate docs), or "".
#[wasm_bindgen]
pub fn compile_mtlx(text: &str, options: &str) -> Result<Compiled, JsError> {
    js(Options::parse(options).and_then(|o| mtlx(text, &o)))
}

/// A Blender material graph document to WGSL and reflection.
#[wasm_bindgen]
pub fn compile_blender(text: &str, options: &str) -> Result<Compiled, JsError> {
    js(Options::parse(options).and_then(|o| blender(text, &o)))
}

/// An MDL module's material to WGSL and reflection.
#[wasm_bindgen]
pub fn compile_mdl(text: &str, options: &str) -> Result<Compiled, JsError> {
    js(Options::parse(options).and_then(|o| mdl(text, &o)))
}

/// The host contract version this build writes (`reflection.contract.version`).
#[wasm_bindgen]
pub fn contract_version() -> u32 {
    shadewire::reflection::CONTRACT_VERSION
}

/// The shadewire version.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
