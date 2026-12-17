//! The steps every back end shares: optimize (when asked), reflect, build the material's tree; the back end
//! prints it.

use super::ast::Module;
use super::compile_options::CompileOptions;
use super::material::{MaterialOptions, append_items, function_items, function_module, material, opacity_material};
use crate::optimize::optimize;
use crate::{BindingOptions, Dag, Error, Location, Reflection, SourceInfo, reflect};

/// A compiled material: the generated code in the back end's language, what a host must bind, and the DAG the
/// code was generated from (optimized when `CompileOptions::optimize`). A compiled function (`Dag::signature`)
/// is the same, its code defining `shadewire_fn_<name>` instead of the entry points.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub code: String,
    /// For a library back end (WGSL, GLSL, HLSL, MSL): the module a host's depth, pick and shadow passes compile
    /// instead of `code`, holding `shadewire_eval_opacity()` and `shadewire_eval_coverage()` and calling only
    /// `reflection.contract.opacity_module.host_functions` (see `material::opacity_material`). `None` for the
    /// others, and for a function.
    pub opacity_code: Option<String>,
    pub reflection: Reflection,
    pub dag: Dag,
    /// The reflection of each function compiled into the code beside the material (`compile_with_functions`), in
    /// the order given; empty otherwise.
    pub functions: Vec<Reflection>,
}

/// Optimizes (when asked), reflects and builds the material's tree, or a function's (`material::function_module`).
pub fn lower(dag: &Dag, source: &SourceInfo, options: &CompileOptions) -> Result<(Module, Reflection, Dag), Error> {
    let bindings = BindingOptions {
        group: options.group,
        first_binding: options.first_binding,
        reserve_uniform_binding: options.reserve_uniform_binding,
    };
    let (reflection, dag) = optimize_and_reflect(dag, source, options, &bindings)?;
    let module = match dag.signature {
        Some(_) => function_module(&dag, &reflection, &material_options(options)),
        None => material(&dag, &reflection, &material_options(options)),
    };
    Ok((module, reflection, dag))
}

fn optimize_and_reflect(
    dag: &Dag,
    source: &SourceInfo,
    options: &CompileOptions,
    bindings: &BindingOptions,
) -> Result<(Reflection, Dag), Error> {
    let dag = if options.optimize { optimize(dag) } else { dag.clone() };
    let mut reflection = reflect(&dag, bindings, source)?;
    if options.host_derivatives {
        super::material::derivative::reflect(&dag, &mut reflection);
    }
    Ok((reflection, dag))
}

fn material_options(options: &CompileOptions) -> MaterialOptions {
    MaterialOptions {
        flip_v: options.flip_v,
        implicit_derivatives: options.implicit_derivatives,
        host_derivatives: options.host_derivatives,
    }
}

/// [`lower`], then `print` the tree and, for a material, the opacity tree (`material::opacity_material`).
pub fn compile_with(
    dag: &Dag,
    source: &SourceInfo,
    options: &CompileOptions,
    print: impl Fn(&Module, &Reflection) -> String,
) -> Result<Compiled, Error> {
    compile_with_functions(dag, &[], source, options, print)
}

fn bad(path: &str, message: &str) -> Error {
    Error::BadValue { at: Location { path: path.to_string(), ..Location::default() }, message: message.to_string() }
}

/// The first binding after every binding `reflection` uses (and after a reserved uniform binding).
fn next_binding(reflection: &Reflection, bindings: &BindingOptions) -> u32 {
    let used = reflection
        .uniform_binding
        .into_iter()
        .chain(reflection.textures.iter().flat_map(|t| [t.binding, t.sampler_binding]));
    let reserved = bindings.reserve_uniform_binding.then_some(bindings.first_binding);
    used.chain(reserved).max().map_or(bindings.first_binding, |b| b + 1)
}

/// The material `dag` with each of `functions` (nodedefs' implementations, `Dag::signature`) compiled into its
/// code, so a host can define a stub as a call of the function of its nodedef (`shadewire_fn_<name>`) in the same
/// module. Each function's resources are its own (`material::nodes::ResourceNames`), bound in the material's group
/// after the material's bindings and those of the functions before it; its reflection is in
/// `Compiled::functions`. Structs, host function declarations and library code they share are written once. The
/// opacity module holds the functions of the stubs it calls. Fails when `dag` is itself a function and
/// `functions` is not empty, when two functions have one name, or when a function's result struct differs from
/// the stub of its nodedef the material calls.
pub fn compile_with_functions(
    dag: &Dag,
    functions: &[Dag],
    source: &SourceInfo,
    options: &CompileOptions,
    print: impl Fn(&Module, &Reflection) -> String,
) -> Result<Compiled, Error> {
    if dag.signature.is_some() && !functions.is_empty() {
        return Err(bad(&dag.surface.model, "functions compile beside a material, not beside a function"));
    }
    let (mut module, reflection, dag) = lower(dag, source, options)?;
    let material_options = material_options(options);
    let mut opacity = dag.signature.is_none().then(|| opacity_material(&dag, &reflection, &material_options));
    let mut bindings = BindingOptions {
        group: options.group,
        first_binding: options.first_binding,
        reserve_uniform_binding: options.reserve_uniform_binding,
    };
    let mut reflections = Vec::new();
    let needed = &reflection.contract.opacity_module.host_functions;
    for function in functions {
        let Some(signature) = &function.signature else {
            return Err(bad(&function.surface.model, "only a function compiles beside a material"));
        };
        if let Some(stub) = dag.stubs.iter().find(|s| s.name == signature.name && *s != signature) {
            let message = format!(
                "the function {} differs from the stub {} the material calls: {} and {} declare the nodedef differently",
                signature.implementation_name(),
                stub.function_name(),
                signature.origin,
                stub.origin
            );
            return Err(bad(&signature.origin, &message));
        }
        let previous = reflections.last().unwrap_or(&reflection);
        bindings = BindingOptions {
            first_binding: next_binding(previous, &bindings),
            reserve_uniform_binding: false,
            ..bindings
        };
        let (own, function) = optimize_and_reflect(function, source, options, &bindings)?;
        let items = function_items(&function, &own, &material_options);
        if let Some(opacity) = &mut opacity
            && needed.contains(&signature.function_name())
        {
            append_items(opacity, items.clone()).map_err(|e| bad(&signature.origin, &e))?;
        }
        append_items(&mut module, items).map_err(|e| bad(&signature.origin, &e))?;
        reflections.push(own);
    }
    Ok(Compiled {
        code: print(&module, &reflection),
        opacity_code: opacity.map(|o| print(&o, &reflection)),
        reflection,
        dag,
        functions: reflections,
    })
}
