//! The `shadewire` Python module, laid out like the Rust crates:
//!
//! - `shadewire.mtlx` (`shadewire_mtlx`): the MaterialX front end, `to_ir`, `material_names` and
//!   `list_dependencies`, with includes read by a Python `resolver`, and the writer, `from_ir`;
//! - `shadewire.blender` (`shadewire_blender`): the Blender material graph front end, `to_ir` and `material_names`;
//! - `shadewire.unreal` (`shadewire_unreal`): the Unreal material graph front end, `to_ir` and `material_names`;
//! - `shadewire.Ir` (`shadewire::Dag`, its `SourceInfo` and the front end's warnings): the IR, with `optimize`,
//!   `dump`, `to_dict` (the document `shadewire::export` writes) and `warnings`;
//! - `shadewire.wgsl`, `shadewire.glsl`, `shadewire.hlsl`, `shadewire.msl` (`shadewire_wgsl` ...): the back ends,
//!   each a `compile` to a `shadewire.Compiled` (the code and its reflection).
//!
//! Built against Python's stable ABI from 3.8 (`abi3-py38`): one build per platform imports in every CPython
//! from 3.8 on. Front-end and back-end calls release the GIL.

use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use shadewire::shader::CompileOptions;
use shadewire::{Dag, SourceInfo};
use shadewire_mtlx::{Resolved, Resolver};
use shadewire_nodes::{IrOptions, Stubs};

create_exception!(shadewire, ShadewireError, PyException, "A document Shadewire cannot read or compile.");

fn error(e: impl std::fmt::Display) -> PyErr {
    ShadewireError::new_err(e.to_string())
}

/// JSON text as Python objects.
fn to_python(py: Python<'_>, json: &str) -> PyResult<Py<PyAny>> {
    Ok(py.import("json")?.call_method1("loads", (json,))?.unbind())
}

fn json<T: serde::Serialize>(value: &T) -> PyResult<String> {
    serde_json::to_string(value).map_err(error)
}

// ---------------------------------------------------------------------------------------------------- the IR

/// A material in Shadewire's IR: a typed DAG computing a shading model's fields (and, for the `surface` model,
/// the closure tree over them). Front ends make it; back ends compile it.
#[pyclass(name = "Ir", module = "shadewire", frozen)]
struct PyIr {
    dag: Dag,
    source: SourceInfo,
    warnings: Vec<String>,
    functions: Vec<Dag>,
}

impl PyIr {
    fn of(ir: shadewire_nodes::MaterialIr) -> PyIr {
        PyIr { dag: ir.dag, source: ir.source, warnings: ir.warnings, functions: ir.functions }
    }

    fn plain(dag: Dag, source: SourceInfo, warnings: Vec<String>) -> PyIr {
        PyIr { dag, source, warnings, functions: Vec::new() }
    }
}

#[pymethods]
impl PyIr {
    /// The IR with Shadewire's optimizer run over it: constants folded, identities removed, equal nodes
    /// shared, closures that constant weights turn off pruned, unused nodes dropped.
    fn optimize(&self, py: Python<'_>) -> PyIr {
        let (dag, functions) = py.detach(|| {
            let functions = self.functions.iter().map(shadewire::optimize::optimize).collect();
            (shadewire::optimize::optimize(&self.dag), functions)
        });
        PyIr { dag, source: self.source.clone(), warnings: self.warnings.clone(), functions }
    }

    /// One line per node, field, closure node and approximation: the text `shadewire ir` prints.
    fn dump(&self) -> String {
        self.dag.dump()
    }

    /// The IR as dicts and lists: nodes, textures, fields, the closure tree (`shadewire ir --json`).
    fn to_dict(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_python(py, &json(&shadewire::export::export(&self.dag))?)
    }

    /// The shading model: `surface` (a closure tree), `standard_surface`, `open_pbr_surface`, `gltf_pbr`, ...
    #[getter]
    fn model(&self) -> &str {
        &self.dag.surface.model
    }

    /// The front end that made it (`mtlx`, `blender`) and the document's version (for Blender, its producer).
    #[getter]
    fn source(&self) -> (String, String) {
        (self.source.source.clone(), self.source.mtlx_version.clone())
    }

    /// What the front end dropped or approximated, one line each (empty for MaterialX today).
    #[getter]
    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    /// The functions the front end made beside the material (a virtual texture writer's, from
    /// `shadewire.unreal.to_ir(writes=...)`), each an `Ir` of model `function`; `mtlx.from_ir` writes them into
    /// the material's document.
    #[getter]
    fn functions(&self) -> Vec<PyIr> {
        self.functions.iter().map(|f| PyIr::plain(f.clone(), self.source.clone(), Vec::new())).collect()
    }

    /// The structure hash: equal for materials whose generated code is equal (uniform values left out).
    #[getter]
    fn structure_hash(&self) -> String {
        shadewire::structure_hash(&self.dag)
    }

    fn __repr__(&self) -> String {
        format!(
            "<shadewire.Ir model={} nodes={} fields={}>",
            self.dag.surface.model,
            self.dag.nodes.len(),
            self.dag.surface.fields.len()
        )
    }
}

// ---------------------------------------------------------------------------------------------------- mtlx

/// A Python `resolver(base, href) -> (location, text)` as the front end's `Resolver` (None: the file system). The
/// front end runs with the GIL released, so each call takes it back; an exception's message is the error.
fn resolver(callable: Option<Py<PyAny>>) -> Resolver {
    let Some(callable) = callable else {
        return Resolver::default();
    };
    Resolver::new(move |base, href| {
        Python::attach(|py| {
            let answer = callable.bind(py).call1((base, href)).and_then(|r| r.extract::<(String, String)>());
            answer.map(|(location, text)| Resolved { location, text }).map_err(|e| e.value(py).to_string())
        })
    })
}

/// MaterialX text to the IR (not optimized). `location` names the document, for messages and as the base its
/// includes resolve against: an OS path for the default resolver, any string `resolver` understands otherwise.
/// `resolver(base, href)` returns an include's `(location, text)` and raises to fail (None reads the file system
/// relative to `base`). `material` picks one (None: the document's only one); `models` are the shading models the
/// caller accepts (None: `open_pbr_surface`, `standard_surface`, `gltf_pbr`, `surface_unlit`; add `surface` for
/// closure trees, which also opens the named models not listed); `values_as_uniforms` keeps authored values as
/// uniforms (False bakes them in, so the optimizer can prune by them); `distill` makes a material that would open
/// into a closure tree an `open_pbr_surface` computed from its lobes, when `models` accepts that model. `stubs`
/// governs a node whose nodedef has no implementation: False refuses it (the default), True compiles every such node
/// as a call of the host function `shadewire_stub_<node>`, a list of node names (a name ending in `*` a prefix)
/// only the nodes it names.
#[pyfunction]
#[pyo3(signature = (text, location=None, material=None, models=None, working_colorspace=None, values_as_uniforms=true, resolver=None, distill=false, stubs=StubsArg::Flag(false)))]
#[allow(clippy::too_many_arguments)]
fn to_ir(
    py: Python<'_>,
    text: String,
    location: Option<String>,
    material: Option<String>,
    models: Option<Vec<String>>,
    working_colorspace: Option<String>,
    values_as_uniforms: bool,
    resolver: Option<Py<PyAny>>,
    distill: bool,
    stubs: StubsArg,
) -> PyResult<PyIr> {
    let mut options = IrOptions { values_as_uniforms, distill, stubs: stubs.into(), ..IrOptions::default() };
    if let Some(models) = models {
        options.models = models;
    }
    if let Some(colorspace) = working_colorspace {
        options.working_colorspace = colorspace;
    }
    let resolver = self::resolver(resolver);
    let ir = py
        .detach(|| shadewire_mtlx::to_ir(&text, location.as_deref(), material.as_deref(), &options, &resolver))
        .map_err(error)?;
    Ok(PyIr::of(ir))
}

/// The implementation of nodedef `nodedef` (a `<nodegraph nodedef=...>` in `text`, its includes or the standard
/// library) as an IR whose model is `function`: the nodedef's inputs its parameters, its outputs the fields. A back
/// end compiles it to `shadewire_fn_<node>` (alone, or beside a material with `functions=`). The other arguments
/// as `to_ir`'s.
#[pyfunction]
#[pyo3(signature = (text, nodedef, location=None, working_colorspace=None, resolver=None, stubs=StubsArg::Flag(false)))]
fn function_ir(
    py: Python<'_>,
    text: String,
    nodedef: String,
    location: Option<String>,
    working_colorspace: Option<String>,
    resolver: Option<Py<PyAny>>,
    stubs: StubsArg,
) -> PyResult<PyIr> {
    let mut options = IrOptions { stubs: stubs.into(), ..IrOptions::default() };
    if let Some(colorspace) = working_colorspace {
        options.working_colorspace = colorspace;
    }
    let resolver = self::resolver(resolver);
    let ir = py
        .detach(|| shadewire_mtlx::function_ir(&text, location.as_deref(), &nodedef, &options, &resolver))
        .map_err(error)?;
    Ok(PyIr::of(ir))
}

/// The nodedefs a MaterialX document (its includes too) implements with nodegraphs, in document order: what
/// `function_ir` compiles. `location` and `resolver` as `to_ir`'s.
#[pyfunction]
#[pyo3(signature = (text, location=None, resolver=None))]
fn implemented_nodedefs(
    py: Python<'_>,
    text: String,
    location: Option<String>,
    resolver: Option<Py<PyAny>>,
) -> PyResult<Vec<String>> {
    let resolver = self::resolver(resolver);
    py.detach(|| shadewire_mtlx::implemented_nodedefs(&text, location.as_deref(), &resolver)).map_err(error)
}

/// `to_ir`'s `stubs`: a flag, or the node names accepted.
#[derive(FromPyObject)]
enum StubsArg {
    Flag(bool),
    Names(Vec<String>),
}

impl From<StubsArg> for Stubs {
    fn from(arg: StubsArg) -> Stubs {
        match arg {
            StubsArg::Flag(false) => Stubs::Refuse,
            StubsArg::Flag(true) => Stubs::Host(None),
            StubsArg::Names(names) => Stubs::Host(Some(names)),
        }
    }
}

/// The names of a MaterialX document's materials, in document order. `location` and `resolver` as `to_ir`'s.
#[pyfunction]
#[pyo3(signature = (text, location=None, resolver=None))]
fn material_names(
    py: Python<'_>,
    text: String,
    location: Option<String>,
    resolver: Option<Py<PyAny>>,
) -> PyResult<Vec<String>> {
    let resolver = self::resolver(resolver);
    py.detach(|| shadewire_mtlx::material_names(&text, location.as_deref(), &resolver)).map_err(error)
}

/// What a document reads besides itself, unresolved and in document order: `{"includes": [...], "files": [...]}`,
/// the `xi:include` hrefs (not followed: list each included document again once fetched) and the `filename` input
/// values with `fileprefix` applied. A host with its own I/O fetches them all, then compiles with a `resolver`
/// serving them from memory. `location` only names the document in errors.
#[pyfunction]
#[pyo3(signature = (text, location=None))]
fn list_dependencies(py: Python<'_>, text: String, location: Option<String>) -> PyResult<Py<PyAny>> {
    let deps = py.detach(|| shadewire_mtlx::list_dependencies(&text, location.as_deref())).map_err(error)?;
    let dict = pyo3::types::PyDict::new(py);
    dict.set_item("includes", deps.includes)?;
    dict.set_item("files", deps.files)?;
    Ok(dict.into_any().unbind())
}

/// An IR as a MaterialX document: `(text, warnings)`. `inline` writes library nodes as their expansions instead of by
/// name; `name` names the `surfacematerial` (the nodegraph is `NG_` and that name). Takes an unoptimized IR (as
/// `to_ir` returns it), and embeds the shadewire definitions the document needs.
#[pyfunction]
#[pyo3(signature = (ir, inline=false, name="material"))]
fn from_ir(py: Python<'_>, ir: &PyIr, inline: bool, name: &str) -> PyResult<(String, Vec<String>)> {
    let options = shadewire_mtlx::WriteOptions { inline, name: name.to_string(), ..Default::default() };
    let written =
        py.detach(|| shadewire_mtlx::from_ir_with_functions(&ir.dag, &ir.functions, &options)).map_err(error)?;
    Ok((written.text, written.warnings))
}

// ---------------------------------------------------------------------------------------------------- blender

/// A Blender material graph (the `shadewire-blender-graph` JSON the Blender extension writes) to the IR (not
/// optimized). `material` picks one (None: the document's only one); `models`, `working_colorspace` and
/// `values_as_uniforms` as `shadewire.mtlx.to_ir`'s. What was dropped or approximated is in `Ir.warnings`.
#[pyfunction]
#[pyo3(name = "to_ir", signature = (text, material=None, models=None, working_colorspace=None, values_as_uniforms=true))]
fn blender_to_ir(
    py: Python<'_>,
    text: String,
    material: Option<String>,
    models: Option<Vec<String>>,
    working_colorspace: Option<String>,
    values_as_uniforms: bool,
) -> PyResult<PyIr> {
    let mut options = IrOptions { values_as_uniforms, ..IrOptions::default() };
    if let Some(models) = models {
        options.models = models;
    }
    if let Some(colorspace) = working_colorspace {
        options.working_colorspace = colorspace;
    }
    let ir = py.detach(|| shadewire_blender::to_ir(&text, material.as_deref(), &options)).map_err(error)?;
    Ok(PyIr::of(ir))
}

/// The names of a Blender graph document's materials, in document order.
#[pyfunction]
#[pyo3(name = "material_names")]
fn blender_material_names(py: Python<'_>, text: String) -> PyResult<Vec<String>> {
    py.detach(|| shadewire_blender::material_names(&text)).map_err(error)
}

// ---------------------------------------------------------------------------------------------------- unreal

/// An Unreal material graph (the `shadewire-unreal-graph` JSON the Unreal plugin writes) to the IR (not
/// optimized). `material` picks one by name or path (None: the document's only one); `models`, `working_colorspace`
/// and `values_as_uniforms` as `shadewire.mtlx.to_ir`'s. What was dropped or approximated is in `Ir.warnings`.
/// `writes`, `(asset, material_type)` pairs, are the runtime virtual textures the primitives the material is
/// written for draw it into: one function per texture in `Ir.functions`. `landscape`, `((x, y, z), (quad_x,
/// quad_y))` in centimetres, places a landscape material's texture coordinate 0 in those functions.
#[pyfunction]
#[pyo3(name = "to_ir", signature = (text, material=None, models=None, working_colorspace=None, values_as_uniforms=true, writes=None, landscape=None))]
#[allow(clippy::too_many_arguments)]
fn unreal_to_ir(
    py: Python<'_>,
    text: String,
    material: Option<String>,
    models: Option<Vec<String>>,
    working_colorspace: Option<String>,
    values_as_uniforms: bool,
    writes: Option<Vec<(String, String)>>,
    landscape: Option<([f64; 3], [f64; 2])>,
) -> PyResult<PyIr> {
    let mut options = IrOptions { values_as_uniforms, ..IrOptions::default() };
    if let Some(models) = models {
        options.models = models;
    }
    if let Some(colorspace) = working_colorspace {
        options.working_colorspace = colorspace;
    }
    let writer = writes.map(|writes| shadewire_unreal::WriterContext {
        writes: writes
            .into_iter()
            .map(|(asset, material_type)| shadewire_unreal::VirtualTextureWrite { asset, material_type })
            .collect(),
        landscape: landscape.map(|(location, quad_size)| shadewire_unreal::LandscapeTransform { location, quad_size }),
    });
    let extras = shadewire_unreal::Extras::default();
    let ir = py
        .detach(|| shadewire_unreal::to_ir_with(&text, material.as_deref(), &options, extras, writer.as_ref()))
        .map_err(error)?;
    Ok(PyIr::of(ir))
}

/// The names of an Unreal graph document's materials, in document order.
#[pyfunction]
#[pyo3(name = "material_names")]
fn unreal_material_names(py: Python<'_>, text: String) -> PyResult<Vec<String>> {
    py.detach(|| shadewire_unreal::material_names(&text)).map_err(error)
}

// ---------------------------------------------------------------------------------------------------- mdl

/// An MDL module to the IR (not optimized). `material` picks one of its exported materials (None: its only one);
/// `paths` is the MDL search path; `location` names the module's file, whose folder relative imports start from.
/// An MDL material is a closure tree: `models` must accept `surface`, or `open_pbr_surface` with `distill`, which
/// computes that model from the lobes. `working_colorspace` and `values_as_uniforms` as `shadewire.mtlx.to_ir`'s.
/// `arguments`, `(name, value)` pairs, replace parameter defaults before the material is evaluated (a USD `Shader`
/// prim's `inputs:*`): a bool, an int (also an enum's value), a float, two to four floats (a vector, or three for a
/// color), a str, or `{"texture": path, "colorspace": "sRGB" | "raw" | "auto"}`; one naming no parameter, or that
/// does not convert to its parameter's type, is an error. `hashes_as_noise`, for a host without bit ops (Blender's
/// shader nodes), draws integer hashes from cell noise and reads vMaterials' flake noise as Worley noise: random as
/// the original, not its numbers.
#[pyfunction]
#[pyo3(name = "to_ir", signature = (text, material=None, models=None, working_colorspace=None, values_as_uniforms=true, paths=None, location=None, distill=false, arguments=None, hashes_as_noise=false))]
#[allow(clippy::too_many_arguments)]
fn mdl_to_ir(
    py: Python<'_>,
    text: String,
    material: Option<String>,
    models: Option<Vec<String>>,
    working_colorspace: Option<String>,
    values_as_uniforms: bool,
    paths: Option<Vec<String>>,
    location: Option<String>,
    distill: bool,
    arguments: Option<Vec<(String, Bound<'_, PyAny>)>>,
    hashes_as_noise: bool,
) -> PyResult<PyIr> {
    let arguments = arguments
        .unwrap_or_default()
        .into_iter()
        .map(|(name, value)| Ok(shadewire_mdl::MdlArgument { value: mdl_arg_value(&name, &value)?, name }))
        .collect::<PyResult<Vec<_>>>()?;
    let mut options = IrOptions { values_as_uniforms, distill, hashes_as_noise, ..IrOptions::default() };
    if let Some(models) = models {
        options.models = models;
    }
    if let Some(colorspace) = working_colorspace {
        options.working_colorspace = colorspace;
    }
    let resolver = shadewire_mdl::Resolver::new(paths.unwrap_or_default().into_iter().map(Into::into).collect());
    let ir = py
        .detach(|| {
            shadewire_mdl::to_ir_with_args(
                &text,
                location.as_deref(),
                material.as_deref(),
                &arguments,
                &options,
                &resolver,
            )
        })
        .map_err(error)?;
    Ok(PyIr::of(ir))
}

/// A Python value as an MDL argument's value (see `mdl_to_ir`); a TypeError naming `name` when it is none of them.
fn mdl_arg_value(name: &str, value: &Bound<'_, PyAny>) -> PyResult<shadewire_mdl::MdlArgValue> {
    use pyo3::types::{PyBool, PyDict, PyInt, PyString};
    use shadewire_mdl::MdlArgValue;
    if value.is_instance_of::<PyBool>() {
        return Ok(MdlArgValue::Bool(value.extract()?));
    }
    if value.is_instance_of::<PyInt>() {
        return Ok(MdlArgValue::Int(value.extract()?));
    }
    if value.is_instance_of::<PyString>() {
        return Ok(MdlArgValue::String(value.extract()?));
    }
    if let Ok(dict) = value.cast::<PyDict>()
        && let Some(path) = dict.get_item("texture")?
    {
        let colorspace = dict.get_item("colorspace")?.map(|c| c.extract::<Option<String>>()).transpose()?.flatten();
        return Ok(MdlArgValue::Texture { path: path.extract()?, colorspace });
    }
    if let Ok(x) = value.extract::<f32>() {
        return Ok(MdlArgValue::Float(vec![x]));
    }
    if let Ok(xs) = value.extract::<Vec<f32>>()
        && (1..=4).contains(&xs.len())
    {
        return Ok(MdlArgValue::Float(xs));
    }
    Err(pyo3::exceptions::PyTypeError::new_err(format!(
        "MDL argument {name}: not a bool, int, float, 1 to 4 floats, str or texture dict"
    )))
}

/// The exported materials of an MDL module, in declaration order.
#[pyfunction]
#[pyo3(name = "material_names", signature = (text, paths=None, location=None))]
fn mdl_material_names(
    py: Python<'_>,
    text: String,
    paths: Option<Vec<String>>,
    location: Option<String>,
) -> PyResult<Vec<String>> {
    let resolver = shadewire_mdl::Resolver::new(paths.unwrap_or_default().into_iter().map(Into::into).collect());
    py.detach(|| shadewire_mdl::material_names(&text, location.as_deref(), &resolver)).map_err(error)
}

/// The IR as a self-contained MDL 1.7 module exporting one material called `name` (made a valid MDL identifier).
/// The IR must be a closure tree or `surface_unlit` (lower with `models=["surface", "surface_unlit"]`).
#[pyfunction]
#[pyo3(name = "compile", signature = (ir, name="material", optimize=true))]
fn compile_mdl(py: Python<'_>, ir: &PyIr, name: &str, optimize: bool) -> PyResult<PyCompiled> {
    let options = shadewire_mdl::MdlOptions { name: name.to_string(), optimize };
    let compiled = py.detach(|| shadewire_mdl::compile(&ir.dag, &ir.source, &options)).map_err(error)?;
    Ok(PyCompiled {
        language: "mdl",
        code: compiled.code,
        opacity_code: compiled.opacity_code,
        reflection: compiled.reflection,
        functions: compiled.functions,
        dag: compiled.dag,
        source: ir.source.clone(),
        warnings: ir.warnings.clone(),
    })
}

// ---------------------------------------------------------------------------------------------------- back ends

/// A compiled material: the generated code in its language (the model's struct, `shadewire_eval_surface()`, the
/// closure functions, declarations of the host functions it calls), what a host must bind and provide (the
/// reflection), and the IR the code was printed from (optimized when the back end was asked to).
#[pyclass(name = "Compiled", module = "shadewire", frozen)]
struct PyCompiled {
    language: &'static str,
    code: String,
    opacity_code: Option<String>,
    reflection: shadewire::Reflection,
    functions: Vec<shadewire::Reflection>,
    dag: Dag,
    source: SourceInfo,
    warnings: Vec<String>,
}

#[pymethods]
impl PyCompiled {
    /// `wgsl`, `glsl`, `hlsl`, `msl` or `mdl`.
    #[getter]
    fn language(&self) -> &str {
        self.language
    }

    #[getter]
    fn code(&self) -> &str {
        &self.code
    }

    /// The opacity module: `shadewire_eval_opacity()` and `shadewire_eval_coverage()` alone, calling only
    /// `reflection["contract"]["opacity_module"]["host_functions"]`, for a host's depth, pick and shadow passes.
    /// None for MDL.
    #[getter]
    fn opacity_code(&self) -> Option<&str> {
        self.opacity_code.as_deref()
    }

    /// Bindings, uniforms (offsets, defaults), textures, the host functions the code calls (`context`), each
    /// field's kind, and the closure tree of a `surface` material.
    #[getter]
    fn reflection(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_python(py, &json(&self.reflection)?)
    }

    /// The reflection of each function compiled beside the material (`functions=`), in the order given.
    #[getter]
    fn functions(&self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        self.functions.iter().map(|r| to_python(py, &json(r)?)).collect()
    }

    /// The name of the struct `shadewire_eval_surface` returns (`Surface`, `StandardSurface`, ...), or a function's
    /// result struct (`<node>_out`).
    #[getter]
    fn model_struct(&self) -> String {
        self.reflection.contract.struct_name.clone()
    }

    /// The IR the code was printed from, with the warnings of the IR the compile started from.
    #[getter]
    fn ir(&self) -> PyIr {
        PyIr::plain(self.dag.clone(), self.source.clone(), self.warnings.clone())
    }

    fn __repr__(&self) -> String {
        format!("<shadewire.Compiled {} model={} {} bytes>", self.language, self.reflection.model, self.code.len())
    }
}

/// The options every back end takes.
fn options(
    group: u32,
    first_binding: u32,
    reserve_uniform_binding: bool,
    flip_v: bool,
    optimize: bool,
    implicit_derivatives: bool,
) -> CompileOptions {
    CompileOptions {
        group,
        first_binding,
        reserve_uniform_binding,
        flip_v,
        optimize,
        implicit_derivatives,
        host_derivatives: false,
        explicit_bindings: true,
    }
}

/// The back ends' signature: a material (or a function) and the functions to compile beside it.
type Backend<'a> = dyn FnOnce(&Dag, &[Dag], &SourceInfo, &CompileOptions) -> Result<shadewire::shader::Compiled, shadewire::Error>
    + Send
    + 'a;

/// Runs a back end with the GIL released.
fn run(
    py: Python<'_>,
    language: &'static str,
    ir: &PyIr,
    functions: Option<Vec<PyRef<'_, PyIr>>>,
    options: CompileOptions,
    backend: Box<Backend<'_>>,
) -> PyResult<PyCompiled> {
    let functions: Vec<Dag> = functions.unwrap_or_default().iter().map(|f| f.dag.clone()).collect();
    let compiled = py.detach(|| backend(&ir.dag, &functions, &ir.source, &options)).map_err(error)?;
    Ok(PyCompiled {
        language,
        code: compiled.code,
        opacity_code: compiled.opacity_code,
        reflection: compiled.reflection,
        functions: compiled.functions,
        dag: compiled.dag,
        source: ir.source.clone(),
        warnings: ir.warnings.clone(),
    })
}

/// The IR to WGSL. `group` and `first_binding` place the uniform block, textures and samplers;
/// `reserve_uniform_binding` keeps `first_binding` for the uniform block even without uniforms; `flip_v`
/// flips V when sampling (images uploaded top row first); `optimize` runs the optimizer first;
/// `implicit_derivatives` False makes the code run in a compute stage (level-0 samples, zero derivatives).
/// `functions`, IRs of nodedefs' implementations (`shadewire.mtlx.function_ir`), are compiled into the material's
/// code as `shadewire_fn_<node>`, so a host can define a stub as a call of its nodedef's; their reflections are
/// `Compiled.functions`. An IR that is itself a function compiles alone.
#[pyfunction]
#[pyo3(name = "compile", signature = (ir, group=2, first_binding=0, reserve_uniform_binding=false, flip_v=true, optimize=true, implicit_derivatives=true, functions=None))]
#[allow(clippy::too_many_arguments)]
fn compile_wgsl(
    py: Python<'_>,
    ir: &PyIr,
    group: u32,
    first_binding: u32,
    reserve_uniform_binding: bool,
    flip_v: bool,
    optimize: bool,
    implicit_derivatives: bool,
    functions: Option<Vec<PyRef<'_, PyIr>>>,
) -> PyResult<PyCompiled> {
    let options = options(group, first_binding, reserve_uniform_binding, flip_v, optimize, implicit_derivatives);
    run(py, "wgsl", ir, functions, options, Box::new(shadewire_wgsl::compile_with_functions))
}

/// The IR to a GLSL library: `version` is the `#version` (desktop 330 and 400 to 460, default 420; with `es`, 300
/// to 320, default 300; any other is a `ShadewireError`). From GLSL 420 and ES 310 the uniform block sits at binding point `uniform_binding` and each
/// texture (a `sampler2D`) at unit `binding`, as reflected; before, bind them by name. The other options as
/// `shadewire.wgsl.compile`.
#[pyfunction]
#[pyo3(name = "compile", signature = (ir, version=None, es=false, group=2, first_binding=0, reserve_uniform_binding=false, flip_v=true, optimize=true, implicit_derivatives=true, functions=None))]
#[allow(clippy::too_many_arguments)]
fn compile_glsl(
    py: Python<'_>,
    ir: &PyIr,
    version: Option<u16>,
    es: bool,
    group: u32,
    first_binding: u32,
    reserve_uniform_binding: bool,
    flip_v: bool,
    optimize: bool,
    implicit_derivatives: bool,
    functions: Option<Vec<PyRef<'_, PyIr>>>,
) -> PyResult<PyCompiled> {
    let version = shadewire_glsl::Version::new(es, version);
    let options = options(group, first_binding, reserve_uniform_binding, flip_v, optimize, implicit_derivatives);
    let backend = move |dag: &Dag, functions: &[Dag], source: &SourceInfo, options: &CompileOptions| {
        shadewire_glsl::compile_with_functions(dag, functions, source, options, version)
    };
    run(py, "glsl", ir, functions, options, Box::new(backend))
}

/// The IR to an HLSL library (shader model 5.1 and up): resources at `register(b|t|s{binding}, space{group})`, as
/// reflected. The options as `shadewire.wgsl.compile`.
#[pyfunction]
#[pyo3(name = "compile", signature = (ir, group=2, first_binding=0, reserve_uniform_binding=false, flip_v=true, optimize=true, implicit_derivatives=true, functions=None))]
#[allow(clippy::too_many_arguments)]
fn compile_hlsl(
    py: Python<'_>,
    ir: &PyIr,
    group: u32,
    first_binding: u32,
    reserve_uniform_binding: bool,
    flip_v: bool,
    optimize: bool,
    implicit_derivatives: bool,
    functions: Option<Vec<PyRef<'_, PyIr>>>,
) -> PyResult<PyCompiled> {
    let options = options(group, first_binding, reserve_uniform_binding, flip_v, optimize, implicit_derivatives);
    run(py, "hlsl", ir, functions, options, Box::new(shadewire_hlsl::compile_with_functions))
}

/// The IR to a Metal Shading Language library: the functions that read the material's resources take them as
/// trailing parameters (the uniform block, then each texture and sampler). The options as
/// `shadewire.wgsl.compile`.
#[pyfunction]
#[pyo3(name = "compile", signature = (ir, group=2, first_binding=0, reserve_uniform_binding=false, flip_v=true, optimize=true, implicit_derivatives=true, functions=None))]
#[allow(clippy::too_many_arguments)]
fn compile_msl(
    py: Python<'_>,
    ir: &PyIr,
    group: u32,
    first_binding: u32,
    reserve_uniform_binding: bool,
    flip_v: bool,
    optimize: bool,
    implicit_derivatives: bool,
    functions: Option<Vec<PyRef<'_, PyIr>>>,
) -> PyResult<PyCompiled> {
    let options = options(group, first_binding, reserve_uniform_binding, flip_v, optimize, implicit_derivatives);
    run(py, "msl", ir, functions, options, Box::new(shadewire_msl::compile_with_functions))
}

// ---------------------------------------------------------------------------------------------------- the module

/// The library version.
#[pyfunction]
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `name` as a submodule of `parent`, importable as `shadewire.<name>`.
fn submodule<'py>(parent: &Bound<'py, PyModule>, name: &str) -> PyResult<Bound<'py, PyModule>> {
    let py = parent.py();
    let module = PyModule::new(py, name)?;
    parent.add_submodule(&module)?;
    py.import("sys")?.getattr("modules")?.set_item(format!("shadewire.{name}"), &module)?;
    Ok(module)
}

#[pymodule]
#[pyo3(name = "_native")]
fn shadewire_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("ShadewireError", m.py().get_type::<ShadewireError>())?;
    m.add("IR_FORMAT_VERSION", shadewire::export::FORMAT_VERSION)?;
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_class::<PyIr>()?;

    let mtlx = submodule(m, "mtlx")?;
    mtlx.add_function(wrap_pyfunction!(to_ir, &mtlx)?)?;
    mtlx.add_function(wrap_pyfunction!(material_names, &mtlx)?)?;
    mtlx.add_function(wrap_pyfunction!(function_ir, &mtlx)?)?;
    mtlx.add_function(wrap_pyfunction!(implemented_nodedefs, &mtlx)?)?;
    mtlx.add_function(wrap_pyfunction!(list_dependencies, &mtlx)?)?;
    mtlx.add_function(wrap_pyfunction!(from_ir, &mtlx)?)?;

    let blender = submodule(m, "blender")?;
    blender.add_function(wrap_pyfunction!(blender_to_ir, &blender)?)?;
    blender.add_function(wrap_pyfunction!(blender_material_names, &blender)?)?;

    let unreal = submodule(m, "unreal")?;
    unreal.add_function(wrap_pyfunction!(unreal_to_ir, &unreal)?)?;
    unreal.add_function(wrap_pyfunction!(unreal_material_names, &unreal)?)?;

    let mdl = submodule(m, "mdl")?;
    mdl.add_function(wrap_pyfunction!(mdl_to_ir, &mdl)?)?;
    mdl.add_function(wrap_pyfunction!(mdl_material_names, &mdl)?)?;
    mdl.add_function(wrap_pyfunction!(compile_mdl, &mdl)?)?;

    m.add_class::<PyCompiled>()?;
    let wgsl = submodule(m, "wgsl")?;
    wgsl.add_function(wrap_pyfunction!(compile_wgsl, &wgsl)?)?;
    let glsl = submodule(m, "glsl")?;
    glsl.add_function(wrap_pyfunction!(compile_glsl, &glsl)?)?;
    let hlsl = submodule(m, "hlsl")?;
    hlsl.add_function(wrap_pyfunction!(compile_hlsl, &hlsl)?)?;
    let msl = submodule(m, "msl")?;
    msl.add_function(wrap_pyfunction!(compile_msl, &msl)?)?;
    Ok(())
}
